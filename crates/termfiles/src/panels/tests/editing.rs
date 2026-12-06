//! Editing the window's groups and panes on screen: the cards over the
//! groups, and what their controls do.

use super::*;

/// Two groups side by side, the left one named, the right one holding two
/// tabs.
const SIDE_BY_SIDE: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { size = "50%", name = "left", tabs = [{ files = { dir = "/" } }] },
      { tabs = [{ files = { dir = "/" } }, { files = { dir = "/tmp" } }] },
    ]
"#;

/// The window drawn again, for the zones and the cards to catch up.
fn redraw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

/// The tab groups, in the dock's order.
fn groups(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<NodeId> {
    cx.update(|_, cx| tab_groups(workspace.read(cx).dock.read(cx)))
}

/// Start editing, as the palette's command does.
fn edit(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.toggle_edit_mode(cx)));
    redraw(cx);
}

/// Click the card's control `what` of the group `node`.
fn click(what: &str, node: NodeId, cx: &mut VisualTestContext) {
    let selector = format!("edit-{what} {node:?}");
    let at = cx
        .debug_bounds(selector.clone().leak())
        .unwrap_or_else(|| panic!("{selector} drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    redraw(cx);
}

#[gpui::test]
fn each_group_has_its_card_while_editing_and_esc_stops(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    cx.update(|window, _| window.activate_window());
    let [left, right] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };
    assert!(
        cx.debug_bounds(format!("edit-card {left:?}").leak())
            .is_none()
    );
    cx.simulate_keystrokes("ctrl-shift-e");
    redraw(cx);
    for node in [left, right] {
        let card = format!("edit-card {node:?}");
        assert!(
            cx.debug_bounds(card.leak()).is_some(),
            "{node:?} has its card"
        );
    }

    cx.simulate_keystrokes("escape");
    redraw(cx);
    assert!(!cx.update(|_, cx| workspace.read(cx).editing));
    assert!(
        cx.debug_bounds(format!("edit-card {left:?}").leak())
            .is_none(),
        "the cards are gone"
    );
}

#[gpui::test]
fn swapping_trades_tabs_and_names_and_keeps_the_sizes(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    edit(&workspace, cx);
    let [left, right] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };
    let before = group_panels(&workspace, cx);
    let sizes = cx.update(|_, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    let width = |node, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .drop_zones
                .bounds(node)
                .unwrap()
                .size
                .width
        })
    };
    let left_width = width(left, cx);

    click("swap-right", left, cx);

    let after = group_panels(&workspace, cx);
    assert_eq!(
        after,
        vec![before[1], before[0]],
        "the shown tabs traded places"
    );
    assert_eq!(
        cx.update(|_, cx| group_sizes(workspace.read(cx).dock.read(cx))),
        vec![sizes[1], sizes[0]],
        "and the rest of their tabs with them"
    );
    let named = cx.update(|_, cx| workspace.read(cx).named_group("left", cx).map(|g| g.node));
    assert_eq!(named, Some(right), "the name went with the tabs");
    assert_eq!(width(left, cx), left_width, "each slot kept its size");
}

#[gpui::test]
fn a_pane_moves_into_the_group_beside(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    edit(&workspace, cx);
    let [_, right] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };

    click("move-left", right, cx);

    let sizes = cx.update(|_, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    assert_eq!(sizes, vec![2, 1], "its tab went left");
    assert!(
        cx.debug_bounds(format!("edit-move-right {right:?}").leak())
            .is_some(),
        "the group it left is still there, with its other tab"
    );
}

#[gpui::test]
fn a_group_is_made_wider_and_narrower(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    edit(&workspace, cx);
    let [left, _] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };
    let width = |cx: &mut VisualTestContext| {
        f32::from(cx.update(|_, cx| {
            workspace
                .read(cx)
                .drop_zones
                .bounds(left)
                .unwrap()
                .size
                .width
        }))
    };
    let before = width(cx);

    click("widen", left, cx);
    let wider = width(cx);
    assert!(wider > before + 10.0, "{before} → {wider}");

    click("narrow", left, cx);
    let back = width(cx);
    assert!((back - before).abs() < 2.0, "{before} → {wider} → {back}");
}

#[gpui::test]
fn a_group_is_named_as_a_key_can_find_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    let [left, right] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };
    let name = |workspace: &Entity<Workspace>, node, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .groups
                .at(node)
                .and_then(|g| g.name.clone())
        })
    };
    let named = |text: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.group_named(right, text.to_string(), cx)
            })
        });
    };

    named("side", cx);
    assert_eq!(name(&workspace, right, cx).as_deref(), Some("side"));
    assert!(cx.update(|_, cx| workspace.read(cx).named_group("side", cx).is_some()));

    named("my side", cx);
    assert_eq!(
        name(&workspace, right, cx).as_deref(),
        Some("side"),
        "not a group's name: refused"
    );
    named("left", cx);
    assert_eq!(
        name(&workspace, right, cx).as_deref(),
        Some("side"),
        "another group's: refused"
    );
    assert_eq!(name(&workspace, left, cx).as_deref(), Some("left"));
}

#[gpui::test]
fn a_group_nothing_could_show_again_is_not_hidden(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    let [left, right] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.hide_group(right, window, cx);
            workspace.hide_group(left, window, cx);
        })
    });
    cx.run_until_parked();
    let hidden = cx.update(|_, cx| {
        let groups = &workspace.read(cx).groups;
        [groups.is_hidden(left), groups.is_hidden(right)]
    });
    assert_eq!(hidden, [true, false], "the named one hides, the other not");
}

#[gpui::test]
fn esc_in_the_palette_closes_it_and_editing_goes_on(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    cx.update(|window, _| window.activate_window());
    edit(&workspace, cx);
    let [_, right] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };
    click("rename", right, cx);
    assert!(cx.update(|_, cx| workspace.read(cx).palette.is_some()));

    cx.simulate_keystrokes("escape");
    redraw(cx);

    let (palette, editing) = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        (workspace.palette.is_some(), workspace.editing)
    });
    assert!(!palette, "the palette closed");
    assert!(editing, "and the window is still being edited");
}

#[gpui::test]
fn the_palette_is_over_the_controls_and_keeps_its_clicks(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    edit(&workspace, cx);
    let [_, right] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };
    click("rename", right, cx);
    let palette = cx.debug_bounds("palette").expect("palette drawn");

    // On the palette, over the right group and its controls.
    let at = palette.right_center() - gpui::point(px(40.0), px(0.0));
    cx.simulate_click(at, Modifiers::none());
    redraw(cx);

    let (open, chosen) = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        (workspace.palette.is_some(), workspace.selection(cx))
    });
    assert!(open, "the click was the palette's: it stays open");
    assert!(chosen.is_empty(), "no group under it was chosen");
}

#[gpui::test]
fn a_group_with_no_button_is_given_one_by_its_icon(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    edit(&workspace, cx);
    let [_, right] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };
    click("icon", right, cx);
    let icons = cx.update(|_, cx| match &workspace.read(cx).pick {
        Some(super::super::prompts::Pick::BarIcon { icons, .. }) => icons.clone(),
        _ => panic!("the icons are offered"),
    });
    let folder = icons
        .iter()
        .position(|icon| icon == "folder")
        .expect("folder");
    cx.update(|_, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.bar_icon_picked(right, &icons, folder, cx)
        })
    });
    let icon = cx.update(|_, cx| {
        workspace
            .read(cx)
            .groups
            .at(right)
            .and_then(|g| g.icon.clone())
    });
    assert_eq!(icon.as_deref(), Some("folder"));
}

#[gpui::test]
fn a_control_names_and_describes_itself_when_the_pointer_rests_on_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE_BY_SIDE);
    cx.update(|window, _| window.activate_window());
    edit(&workspace, cx);
    let [left, _] = groups(&workspace, cx)[..] else {
        panic!("two groups");
    };
    let at = cx
        .debug_bounds(format!("edit-swap-right {left:?}").leak())
        .expect("drawn")
        .center();

    assert!(
        cx.debug_bounds("edit-tip Swap right").is_none(),
        "no tooltip before the pointer rests on it"
    );
    cx.simulate_mouse_move(at, None, Modifiers::none());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    redraw(cx);

    assert!(
        cx.debug_bounds("edit-tip Swap right").is_some(),
        "its name is shown"
    );
    let about = "edit-tip-about Trade places with the group right: tabs, name and icon go \
                 along, each place keeps its size.";
    assert!(cx.debug_bounds(about).is_some(), "and what it does");
}
