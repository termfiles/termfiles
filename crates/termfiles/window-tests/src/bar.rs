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
    redraw(cx);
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
    let drawn = cx.update(|_, cx| workspace.read(cx).bar_shown(cx));
    assert!(!drawn);
}

/// Two groups, neither in the bar.
const TWO: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { tabs = [{ files = { dir = "/" } }] },
      { tabs = [{ terminal = { shell = "@cat@" } }] },
    ]
"#;

/// A tab dragged onto the bar, which shows itself for the drag, puts its
/// group in the bar with `[bar] default-icon`, and stays where it was.
#[gpui::test]
fn a_tab_dropped_on_the_bar_puts_its_group_in(cx: &mut TestAppContext) {
    cx.update(|cx| {
        termfiles_ui::settings::install(
            cx,
            termfiles_ui::settings::Settings {
                bar: termfiles_ui::settings::BarSettings {
                    default_icon: "bot".into(),
                },
                ..Default::default()
            },
        )
    });
    let (workspace, _, cx) = workspace_from(cx, TWO);
    assert!(with_icons(&workspace, cx).is_empty());
    assert!(
        !cx.update(|_, cx| workspace.read(cx).bar_shown(cx)),
        "no bar yet"
    );

    let groups: Vec<gpui::Bounds<gpui::Pixels>> = cx.update(|_window, cx| {
        let workspace = workspace.read(cx);
        tab_groups(workspace.dock.read(cx))
            .into_iter()
            .map(|node| workspace.dock_shared.bounds(node).expect("drawn"))
            .collect()
    });
    let close = cx.debug_bounds("title-button-×").expect("a tab drawn");
    let own = groups
        .iter()
        .find(|each| each.contains(&close.center()))
        .expect("the × is in a group");
    let grab = groups[0].origin + gpui::Point::new(px(24.0), close.center().y - own.top());
    let size = cx.update(|window, _| window.viewport_size());
    // The bar's middle, along the bottom, where it shows itself.
    let bottom = gpui::Point::new(size.width / 2.0, size.height - px(15.0));
    drag_and_release(cx, grab, bottom, Modifiers::none());

    let added = with_icons(&workspace, cx);
    assert_eq!(added.len(), 1, "{added:?}");
    assert_eq!(added[0].1, "bot", "the default icon");
    assert!(button(added[0].0, cx).is_some(), "its button drawn");
    let tabs = cx.update(|_, cx| tab_groups(workspace.read(cx).dock.read(cx)).len());
    assert_eq!(tabs, 2, "the tab stayed in its group");
}

/// A button's menu gives it another icon, from every one there is with
/// the one it has first, or takes it out of the bar: a hidden group with
/// no name is shown then, as nothing else could show it.
#[gpui::test]
fn a_buttons_menu_changes_its_icon_or_takes_it_out(cx: &mut TestAppContext) {
    use termfiles_ui::actions::workspace::{ChangeBarIcon, RemoveFromBar};

    let (workspace, _, cx) = workspace_from(cx, SIDES);
    let (node, icon, _) = with_icons(&workspace, cx)[1].clone();
    assert_eq!(icon, "square-terminal");

    cx.dispatch_action(ChangeBarIcon(node.into()));
    cx.run_until_parked();
    let rows = cx.update(|_, cx| {
        workspace
            .read(cx)
            .palette
            .as_ref()
            .map(|palette| palette.titles(cx))
    });
    let rows = rows.expect("the icons listed");
    assert_eq!(rows[0], "square-terminal (now)");
    assert!(rows.len() > 1000, "every icon: {}", rows.len());
    let bot = rows
        .iter()
        .position(|row| row == "bot")
        .expect("bot among them");
    cx.update(|window, cx| workspace.update(cx, |w, cx| w.run_palette(bot, window, cx)));
    cx.run_until_parked();
    assert_eq!(with_icons(&workspace, cx)[1].1, "bot");

    assert!(with_icons(&workspace, cx)[1].2, "hidden");
    cx.dispatch_action(RemoveFromBar(node.into()));
    cx.run_until_parked();
    let left: Vec<String> = with_icons(&workspace, cx)
        .into_iter()
        .map(|(_, icon, _)| icon)
        .collect();
    assert_eq!(left, ["folder"], "out of the bar");
    let hidden = cx.update(|_, cx| workspace.read(cx).groups.at(node).map(|group| group.hidden));
    assert_eq!(hidden, Some(false), "shown, as it has no name");
}
