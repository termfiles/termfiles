//! Groups chosen while editing, acted on together.

use super::*;
use gpui::Pixels;

/// Three groups in a row, of different widths, the first named.
const ROW: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { size = "20%", name = "a", tabs = [{ files = { dir = "/" } }] },
      { size = "30%", tabs = [{ files = { dir = "/" } }] },
      { tabs = [{ files = { dir = "/tmp" } }] },
    ]
"#;

/// A group beside a column of two, the column's top the shorter.
const COLUMN: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { size = "30%", tabs = [{ files = { dir = "/" } }] },
      { split = "vertical", children = [
          { size = "30%", tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ files = { dir = "/" } }] },
      ] },
    ]
"#;

fn redraw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// The window being edited, and its groups in the dock's order.
fn editing<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, Vec<NodeId>, &'a mut VisualTestContext) {
    let (workspace, _, cx) = workspace_from(cx, text);
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.toggle_edit_mode(cx)));
    redraw(cx);
    let groups = cx.update(|_, cx| tab_groups(workspace.read(cx).dock.read(cx)));
    (workspace, groups, cx)
}

fn click(what: &str, node: NodeId, cx: &mut VisualTestContext) {
    let selector = format!("edit-{what} {node:?}");
    let at = cx
        .debug_bounds(selector.clone().leak())
        .unwrap_or_else(|| panic!("{selector} drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    redraw(cx);
}

/// Click the button `what` of the bar over the window.
fn click_bar(what: &str, cx: &mut VisualTestContext) {
    let selector = format!("edit-{what}");
    let at = cx
        .debug_bounds(selector.clone().leak())
        .unwrap_or_else(|| panic!("{selector} drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    redraw(cx);
}

fn chosen(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<NodeId> {
    cx.update(|_, cx| workspace.read(cx).selection(cx))
}

fn size(
    workspace: &Entity<Workspace>,
    node: NodeId,
    cx: &mut VisualTestContext,
) -> gpui::Size<Pixels> {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .drop_zones
            .bounds(node)
            .expect("drawn")
            .size
    })
}

#[gpui::test]
fn a_group_is_chosen_by_its_button_or_a_click_on_it(cx: &mut TestAppContext) {
    let (workspace, groups, cx) = editing(ROW, cx);
    click("select", groups[0], cx);
    let card = cx
        .debug_bounds(format!("edit-card {:?}", groups[1]).leak())
        .expect("drawn");
    // Below the buttons, on the dimmed group.
    let below = card.bottom_left() + gpui::point(px(4.0), px(8.0));
    cx.simulate_click(below, Modifiers::none());
    redraw(cx);
    assert_eq!(chosen(&workspace, cx), vec![groups[0], groups[1]]);

    click("select", groups[0], cx);
    assert_eq!(
        chosen(&workspace, cx),
        vec![groups[1]],
        "chosen again, let go"
    );

    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.toggle_edit_mode(cx)));
    assert!(chosen(&workspace, cx).is_empty(), "leaving lets go of all");
}

#[gpui::test]
fn one_bar_over_the_window_acts_on_the_chosen_and_stops_editing(cx: &mut TestAppContext) {
    let (workspace, groups, cx) = editing(ROW, cx);
    assert!(
        cx.debug_bounds("edit-merge").is_some(),
        "the bar is there before any is chosen"
    );
    click("select", groups[0], cx);
    click("select", groups[1], cx);
    for node in &groups {
        let per_group = format!("edit-merge {node:?}");
        assert!(
            cx.debug_bounds(per_group.leak()).is_none(),
            "none over a group"
        );
    }
    let bar = cx.debug_bounds("edit-bar").expect("drawn");
    let first = cx
        .debug_bounds(format!("edit-over {:?}", groups[0]).leak())
        .expect("drawn");
    assert!(
        bar.top() < first.top() + px(60.0),
        "over the top of the window"
    );

    click_bar("done", cx);
    assert!(
        !cx.update(|_, cx| workspace.read(cx).editing),
        "editing stopped"
    );
}

#[gpui::test]
fn chosen_groups_in_a_row_come_out_as_wide(cx: &mut TestAppContext) {
    let (workspace, groups, cx) = editing(ROW, cx);
    let middle = size(&workspace, groups[1], cx).width;
    click("select", groups[0], cx);
    click("select", groups[2], cx);

    click_bar("equalize", cx);

    let [a, b, c] = [0, 1, 2].map(|ix| f32::from(size(&workspace, groups[ix], cx).width));
    assert!((a - c).abs() < 2.0, "{a} and {c} the same");
    assert!(
        (b - f32::from(middle)).abs() < 2.0,
        "the one between kept {b}"
    );
}

#[gpui::test]
fn a_group_beside_a_column_comes_out_as_wide_as_the_column(cx: &mut TestAppContext) {
    let (workspace, groups, cx) = editing(COLUMN, cx);
    let [left, top, bottom] = groups[..] else {
        panic!("three groups");
    };
    for node in [left, top, bottom] {
        click("select", node, cx);
    }

    click_bar("equalize", cx);

    let width = |node, cx: &mut VisualTestContext| f32::from(size(&workspace, node, cx).width);
    let height = |node, cx: &mut VisualTestContext| f32::from(size(&workspace, node, cx).height);
    assert!((width(left, cx) - width(top, cx)).abs() < 2.0);
    assert!((height(top, cx) - height(bottom, cx)).abs() < 2.0);
}

#[gpui::test]
fn two_chosen_groups_swap_wherever_they_are(cx: &mut TestAppContext) {
    let (workspace, groups, cx) = editing(ROW, cx);
    let before = group_panels(&workspace, cx);
    click("select", groups[0], cx);
    click("select", groups[2], cx);

    click_bar("swap-chosen", cx);

    assert_eq!(
        group_panels(&workspace, cx),
        vec![before[2], before[1], before[0]],
        "the ends traded places, past the middle"
    );
    let named = cx.update(|_, cx| {
        workspace
            .read(cx)
            .named_group("a", cx)
            .map(|group| group.node)
    });
    assert_eq!(named, Some(groups[2]), "the name went along");
}

#[gpui::test]
fn chosen_groups_merge_into_the_one_chosen_first(cx: &mut TestAppContext) {
    let (workspace, groups, cx) = editing(ROW, cx);
    for node in [groups[2], groups[0], groups[1]] {
        click("select", node, cx);
    }
    let order = cx.debug_bounds(format!("edit-order {:?}", groups[2]).leak());
    assert!(order.is_some(), "the one chosen first is numbered");

    click_bar("merge", cx);

    let groups_left = cx.update(|_, cx| tab_groups(workspace.read(cx).dock.read(cx)));
    let sizes = cx.update(|_, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    assert_eq!(
        groups_left,
        vec![groups[2]],
        "into the last group, chosen first"
    );
    assert_eq!(sizes, vec![3], "every tab in it, the others gone");
    assert!(chosen(&workspace, cx).is_empty());
}

#[gpui::test]
fn chosen_groups_hide_lock_and_close_together(cx: &mut TestAppContext) {
    let (workspace, groups, cx) = editing(ROW, cx);
    click("select", groups[1], cx);
    click("select", groups[2], cx);

    click_bar("lock-chosen", cx);
    let locked = cx.update(|_, cx| groups.map_immutable(&workspace, cx));
    assert_eq!(locked, vec![false, true, true]);
    click_bar("lock-chosen", cx);
    let locked = cx.update(|_, cx| groups.map_immutable(&workspace, cx));
    assert_eq!(locked, vec![false, false, false], "all locked: unlocked");

    click_bar("close-chosen", cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| workspace.run_palette(0, window, cx))
    });
    redraw(cx);
    let sizes = cx.update(|_, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    assert_eq!(sizes, vec![1], "the two chosen closed, their panes and all");

    click("select", groups[0], cx);
    click_bar("hide-chosen", cx);
    assert!(
        cx.update(|_, cx| workspace.read(cx).groups.is_hidden(groups[0])),
        "the named one hid"
    );
}

/// Whether each of the groups is immutable.
trait MapImmutable {
    fn map_immutable(&self, workspace: &Entity<Workspace>, cx: &App) -> Vec<bool>;
}

impl MapImmutable for Vec<NodeId> {
    fn map_immutable(&self, workspace: &Entity<Workspace>, cx: &App) -> Vec<bool> {
        self.iter()
            .map(|node| workspace.read(cx).is_immutable(*node))
            .collect()
    }
}
