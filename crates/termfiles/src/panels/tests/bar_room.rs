//! The bar's room is taken from the groups along the window's bottom, and
//! given back to them: a group away from the bottom keeps its height.

use super::*;

/// A group over another, the top one the taller.
const STACKED: &str = r#"
    version = 1
    [root]
    split = "vertical"
    children = [
      { size = "70%", tabs = [{ files = { dir = "/" } }] },
      { tabs = [{ files = { dir = "/" } }] },
    ]
"#;

/// A group over a column of two, beside a group as tall as the window.
const NESTED: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { split = "vertical", children = [
          { size = "40%", tabs = [{ files = { dir = "/" } }] },
          { split = "vertical", children = [
              { size = "50%", tabs = [{ files = { dir = "/" } }] },
              { tabs = [{ files = { dir = "/" } }] },
          ] },
      ] },
      { tabs = [{ files = { dir = "/" } }] },
    ]
"#;

/// Each group's height as drawn, in the dock's order.
fn heights(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<f32> {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.update(|_window, cx| {
        let workspace = workspace.read(cx);
        tab_groups(workspace.dock.read(cx))
            .into_iter()
            .map(|node| {
                f32::from(
                    workspace
                        .drop_zones
                        .bounds(node)
                        .expect("drawn")
                        .size
                        .height,
                )
            })
            .collect()
    })
}

/// Put the group of the dock's first pane in the bar, then take it out:
/// each group's heights before, with the bar, and after.
///
/// The dock itself keeps its height throughout: made shorter, it would
/// rescale every split in proportion, a frame drawn that way before any
/// setting right. The bar lies over its bottom, under every group.
fn with_and_without_bar(text: &str, cx: &mut TestAppContext) -> [Vec<f32>; 3] {
    let (workspace, _, cx) = workspace_from(cx, text);
    let before = heights(&workspace, cx);
    let dock = cx.debug_bounds("dock-area").expect("the dock drawn");
    let (panel, node) = cx.update(|_, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        let tree = dock.layout(DockPlacement::Center).unwrap();
        let panel = tree.panels().next().unwrap();
        (panel, tree.find_panel_node(panel).unwrap())
    });
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.add_to_bar(panel, cx)));
    assert!(cx.update(|_, cx| workspace.read(cx).bar_shown(cx)));
    let with_bar = heights(&workspace, cx);
    assert_eq!(
        cx.debug_bounds("dock-area"),
        Some(dock),
        "the dock kept its height"
    );
    let bar = cx.debug_bounds("bar").expect("the bar drawn");
    let lowest = cx.update(|_window, cx| {
        let workspace = workspace.read(cx);
        tab_groups(workspace.dock.read(cx))
            .into_iter()
            .filter_map(|node| workspace.drop_zones.bounds(node))
            .map(|zone| zone.bottom())
            .fold(px(0.0), |lowest, bottom| lowest.max(bottom))
    });
    assert!(
        lowest <= bar.top(),
        "every group ends over the bar: {lowest:?}, {bar:?}"
    );
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.remove_from_bar(node, window, cx)
        })
    });
    assert!(!cx.update(|_, cx| workspace.read(cx).bar_shown(cx)));
    let after = heights(&workspace, cx);
    [before, with_bar, after]
}

#[gpui::test]
fn the_bar_takes_its_room_from_the_bottom_group(cx: &mut TestAppContext) {
    let [before, with_bar, after] = with_and_without_bar(STACKED, cx);
    assert_eq!(with_bar[0], before[0], "the top group keeps its height");
    assert_eq!(
        with_bar[1],
        before[1] - 30.0,
        "the bottom one gives the bar's"
    );
    assert_eq!(after, before, "and has it back when the bar goes");
}

/// Down a column of splits, only the group at its bottom gives the room;
/// the group beside the column reaches the bottom too, and gives it too.
#[gpui::test]
fn only_the_groups_along_the_bottom_give_room(cx: &mut TestAppContext) {
    let [before, with_bar, after] = with_and_without_bar(NESTED, cx);
    assert_eq!(
        with_bar,
        [before[0], before[1], before[2] - 30.0, before[3] - 30.0],
        "from {before:?}"
    );
    assert_eq!(after, before);
}
