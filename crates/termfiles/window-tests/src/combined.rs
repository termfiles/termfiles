//! A combined tab: groups of its own, switched, closed and saved as one tab.

use super::*;
use termfiles_protocol::layout;
use termfiles_ui::actions::workspace::{SplitPane, SplitPaneInTab, ToggleGroup};
use termfiles_ui::panels::dock::combined::CombinedPanel;
use termfiles_ui::panels::panel::Panel;

/// Beside a file pane, `c`, a combined tab: places at its left, and right of
/// them a group with the file pane they feed, `a`, and one more, `b`.
const COMBINED: &str = r#"
    version = 1
    [root]
    name = "all"
    tabs = [
      { split = "horizontal", children = [
        { size = "20%", name = "side", tabs = [{ places = { name = "p", feeds = [{ dir = ["a"] }], attached-to-all = ["a", "b"] } }] },
        { name = "main", tabs = [{ files = { dir = "/", name = "a" } }, { files = { dir = "/tmp", name = "b" } }] },
      ] },
      { files = { dir = "/usr", name = "c" } },
    ]
"#;

/// [`COMBINED`] with `c` the tab shown.
fn behind() -> String {
    COMBINED.replace(r#"name = "c""#, r#"name = "c", shown = true"#)
}

/// [`COMBINED`] beside one more group, with the file pane `d`.
fn beside() -> String {
    let tabs = COMBINED.split_once("name = \"all\"").expect("the root's").1;
    let tabs = tabs.trim().strip_prefix("tabs = ").expect("its tabs");
    format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ size = "70%", name = "all", tabs = {tabs} }},
          {{ name = "right", tabs = [{{ files = {{ dir = "/var", name = "d" }} }}] }},
        ]
        "#
    )
}

/// The pane its layout named `name`.
fn pane(name: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> EntityId {
    cx.update(|_, cx| workspace.read(cx).pane_names.panel(name))
        .unwrap_or_else(|| panic!("a pane named {name}"))
}

/// The names of the panes there are, in the order the window lists them.
fn open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        { workspace.all_panels(cx).into_iter() }
            .map(|panel| match workspace.pane_names.name_of(panel.id()) {
                Some(name) => name.to_string(),
                None => "?".to_string(),
            })
            .collect()
    })
}

/// The name of the pane with focus.
fn focused(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    cx.run_until_parked();
    cx.update(|window, cx| {
        let workspace = workspace.read(cx);
        let panel = workspace.focused_panel(window, cx)?;
        Some(workspace.pane_names.name_of(panel.id())?.to_string())
    })
}

/// The names of the panes in view.
fn in_view(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        let shown = workspace.shown_panes(&workspace.groups_in_view(cx), cx);
        { shown.iter() }
            .filter_map(|panel| Some(workspace.pane_names.name_of(panel.id())?.to_string()))
            .collect()
    })
}

/// The combined tabs there are.
fn combined(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<Entity<CombinedPanel>> {
    cx.update(|_, cx| workspace.read(cx).combined_panels(cx))
}

/// The group named `name`.
fn group(name: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> NodeId {
    cx.update(|_, cx| workspace.read(cx).named_group(name, cx))
        .unwrap_or_else(|| panic!("a group named {name}"))
        .node
}

/// Where the group named `name` was drawn.
fn drawn_at(
    name: &str,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> gpui::Bounds<gpui::Pixels> {
    redraw(cx);
    let node = group(name, workspace, cx);
    cx.update(|_, cx| workspace.read(cx).dock_shared.bounds(node))
        .unwrap_or_else(|| panic!("{name} drawn"))
}

fn close(workspace: &Entity<Workspace>, panel: EntityId, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.remove_panel(panel, window, cx)
        })
    });
    cx.run_until_parked();
}

fn saved(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> layout::Node {
    redraw(cx);
    cx.update(|_, cx| workspace.read(cx).layout_root(cx))
        .expect("a root")
}

/// The share the first group has in the combined tab first in `root`.
fn first_share(root: &mut layout::Node) -> &mut Option<layout::Length> {
    let layout::Node::Tabs(group) = root else {
        panic!("a group: {root:?}");
    };
    let layout::GroupTab::Combined(layout::Node::Split { children, .. }) = &mut group.tabs[0]
    else {
        panic!("a combined tab");
    };
    &mut children[0].0
}

/// The groups of a combined tab are arranged as a window's are, and the panes
/// in it are the window's.
#[gpui::test]
fn a_combined_tab_draws_its_groups_as_the_window_does(cx: &mut TestAppContext) {
    let (workspace, (width, _), cx) = workspace_from(cx, COMBINED);
    assert_eq!(open(&workspace, cx), ["p", "a", "b", "c"]);
    assert_eq!(combined(&workspace, cx).len(), 1);
    let (side, main) = (
        drawn_at("side", &workspace, cx),
        drawn_at("main", &workspace, cx),
    );
    let share = |bounds: gpui::Bounds<gpui::Pixels>| f32::from(bounds.size.width) / width;
    assert!((share(side) - 0.2).abs() < 0.01, "{side:?} of {width}");
    assert!((share(main) - 0.8).abs() < 0.01, "{main:?} of {width}");
    assert!(side.right() <= main.left() + gpui::px(2.0));
    let tabs = drawn_at("all", &workspace, cx);
    assert!(
        side.top() - tabs.top() >= gpui::px(36.0),
        "under the tabs of the group it is in: {side:?} in {tabs:?}"
    );
}

/// Focus starts on a pane in it, and comes back to the one that had it last;
/// the tab has that pane's title.
#[gpui::test]
fn a_combined_tab_gives_focus_back_to_the_pane_that_had_it(cx: &mut TestAppContext) {
    // Without `b`, only the outer group has a second tab.
    let text = COMBINED
        .replace(r#", { files = { dir = "/tmp", name = "b" } }"#, "")
        .replace(r#"["a", "b"]"#, r#"["a"]"#);
    let (workspace, _, cx) = workspace_from(cx, &text);
    cx.update(|window, _| window.activate_window());
    redraw(cx);
    assert_eq!(focused(&workspace, cx).as_deref(), Some("a"));
    let tab = combined(&workspace, cx).remove(0);
    let front =
        |cx: &mut VisualTestContext| cx.update(|_, cx| tab.read(cx).front.as_ref().map(Panel::id));
    let places = pane("p", &workspace, cx);
    assert_eq!(front(cx), Some(pane("a", &workspace, cx)));

    let at = drawn_at("side", &workspace, cx).center();
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(focused(&workspace, cx).as_deref(), Some("p"));
    assert_eq!(front(cx), Some(places));

    let second = cx.debug_bounds("tab-1").expect("the tab of `c`");
    cx.simulate_click(second.center(), Modifiers::none());
    redraw(cx);
    assert_eq!(focused(&workspace, cx).as_deref(), Some("c"));
    assert_eq!(front(cx), Some(places), "it is not in the tab");

    let second = cx.debug_bounds("tab-1").expect("the tab of `c`");
    let first = gpui::point(second.left() - px(12.0), second.center().y);
    cx.simulate_click(first, Modifiers::none());
    redraw(cx);
    assert_eq!(focused(&workspace, cx).as_deref(), Some("p"));
}

/// Its × closes every pane in it, and focus goes to the tab shown in its place.
#[gpui::test]
fn closing_a_combined_tab_closes_what_is_in_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    cx.update(|window, _| window.activate_window());
    redraw(cx);
    let tab = combined(&workspace, cx).remove(0).downgrade();
    let x = cx.debug_bounds("title-close").is_some();
    assert!(x, "the tab has its ×");
    let id = tab.entity_id();
    close(&workspace, id, cx);
    assert_eq!(open(&workspace, cx), ["c"]);
    assert_eq!(focused(&workspace, cx).as_deref(), Some("c"));
    assert!(tab.upgrade().is_none(), "nothing holds on to it");
}

/// It goes with its last pane, here the places that close once the file panes
/// have.
#[gpui::test]
fn a_combined_tab_goes_with_the_last_pane_in_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    cx.update(|window, _| window.activate_window());
    redraw(cx);
    for (name, left) in [("a", &["p", "b", "c"][..]), ("b", &["c"])] {
        let pane = pane(name, &workspace, cx);
        close(&workspace, pane, cx);
        assert_eq!(open(&workspace, cx), left);
    }
    assert!(combined(&workspace, cx).is_empty());
    redraw(cx);
    let c = pane("c", &workspace, cx);
    assert_eq!(group_panels(&workspace, cx), [c]);

    close(&workspace, c, cx);
    assert!(cx.windows().is_empty(), "the window goes with its last");
}

/// Alone in the window, it takes the window with it.
#[gpui::test]
fn a_window_closes_with_the_last_pane_of_its_combined_tab(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        tabs = [{ tabs = [{ tabs = [{ files = { dir = "/", name = "a" } }] }] }]
        "#,
    );
    assert_eq!(combined(&workspace, cx).len(), 2, "one in the other");
    let a = pane("a", &workspace, cx);
    close(&workspace, a, cx);
    assert!(cx.windows().is_empty());
}

/// It is saved as it was read, whether or not it has been drawn.
#[gpui::test]
fn a_combined_tab_is_saved_with_its_groups(cx: &mut TestAppContext) {
    for text in [COMBINED.to_string(), behind()] {
        let read = layout::Layout::parse(&text, termfiles_ui::is_icon, home()).expect("the layout");
        let (workspace, _, cx) = workspace_from(cx, &text);
        let mut root = saved(&workspace, cx);
        let asked = Some(layout::Length::Percent(20.0));
        // Drawn, it is measured, inside the margin round the window; not drawn,
        // it is as it was asked for.
        let share = first_share(&mut root);
        if text == COMBINED {
            let Some(layout::Length::Percent(drawn)) = *share else {
                panic!("a share: {share:?}");
            };
            assert!((drawn - 20.0).abs() < 0.2, "{drawn}%");
            *share = asked;
        }
        assert_eq!(root, read.root, "{text}");
        let text = layout::replace_root(layout::BUILTIN, &root, termfiles_ui::is_icon, home());
        let text = text.expect("it can be read");
        let again = layout::Layout::parse(&text, termfiles_ui::is_icon, home()).unwrap();
        assert_eq!(again.root, root, "{text}");
    }
}

/// Behind another tab, its panes are not where focus starts, and focusing one
/// brings it to the front.
#[gpui::test]
fn a_group_in_a_combined_tab_behind_another_is_brought_to_the_front(cx: &mut TestAppContext) {
    let text = behind().replace(r#"name = "side","#, r#"name = "side", icon = "folder","#);
    let (workspace, _, cx) = workspace_from(cx, &text);
    cx.update(|window, _| window.activate_window());
    redraw(cx);
    assert_eq!(focused(&workspace, cx).as_deref(), Some("c"));
    let side = group("side", &workspace, cx);

    let button = cx.debug_bounds(format!("bar-{side:?}").leak());
    cx.simulate_click(button.expect("its button").center(), Modifiers::none());
    redraw(cx);
    assert_eq!(focused(&workspace, cx).as_deref(), Some("p"));
    let hidden =
        |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).groups.is_hidden(side));
    assert!(!hidden(cx), "seen now, not hidden");

    cx.dispatch_action(ToggleGroup {
        group: "side".into(),
    });
    redraw(cx);
    assert!(hidden(cx), "in view, it is hidden");
    assert_eq!(focused(&workspace, cx).as_deref(), Some("a"));
}

/// A pane in it is split in it, beside or as a tab.
#[gpui::test]
fn a_pane_in_a_combined_tab_is_split_in_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    let a = pane("a", &workspace, cx);
    let groups = |cx: &mut VisualTestContext| {
        let tab = combined(&workspace, cx).remove(0);
        cx.update(|_, cx| group_sizes(tab.read(cx).dock.read(cx)))
    };
    cx.dispatch_action(SplitPaneInTab(a.into()));
    redraw(cx);
    assert_eq!(groups(cx), [1, 3]);
    assert_eq!(open(&workspace, cx), ["p", "a", "?", "b", "c"]);
    cx.dispatch_action(SplitPane(a.into()));
    redraw(cx);
    assert_eq!(groups(cx), [1, 3, 1]);
}

/// The window's controls are over the groups in it, not over the one it is a
/// tab of; and panes and groups trade places in and out of it.
#[gpui::test]
fn groups_are_edited_across_a_combined_tab(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &beside());
    toggle_editing(&workspace, cx);
    let card = |name: &str, cx: &mut VisualTestContext| {
        let node = group(name, &workspace, cx);
        cx.debug_bounds(format!("edit-card {node:?}").leak())
            .is_some()
    };
    assert!(card("side", cx) && card("main", cx) && card("right", cx));
    assert!(!card("all", cx), "the groups in it are under its controls");

    // `a`, the one shown, goes out of it.
    let (main, right) = (
        group("main", &workspace, cx),
        group("right", &workspace, cx),
    );
    click_control("move-right", main, cx);
    assert_eq!(open(&workspace, cx), ["p", "b", "c", "d", "a"]);

    click_control("swap-right", main, cx);
    assert_eq!(open(&workspace, cx), ["p", "d", "a", "c", "b"]);
    assert_eq!(group("main", &workspace, cx), right, "its name went along");

    // Its groups merged into the one outside, it is gone.
    let nodes = cx.update(|_, cx| workspace.read(cx).groups_in_view(cx));
    assert_eq!(nodes.len(), 3);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            for node in nodes {
                workspace.toggle_selected(node, cx);
            }
            workspace.merge_selected_into(right, window, cx);
        })
    });
    redraw(cx);
    assert_eq!(open(&workspace, cx), ["c", "b", "p", "d", "a"]);
    assert!(combined(&workspace, cx).is_empty());
}

/// Drag the first tab of the group `from` to `to`.
fn drag_tab(
    from: &str,
    to: gpui::Point<gpui::Pixels>,
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) {
    let at = drawn_at(from, workspace, cx).origin + gpui::point(px(30.0), px(24.0));
    drag_and_release(cx, at, to, Modifiers::none());
    redraw(cx);
}

/// A tab is dragged within its combined tab, out of it, and into it, onto a
/// group's pane or beside it.
#[gpui::test]
fn a_tab_is_dragged_in_and_out_of_a_combined_tab(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &beside());
    cx.update(|window, _| window.activate_window());
    let center = |name: &str, cx: &mut VisualTestContext| drawn_at(name, &workspace, cx).center();
    let sizes = |cx: &mut VisualTestContext| {
        let tab = combined(&workspace, cx).remove(0);
        cx.update(|_, cx| group_sizes(tab.read(cx).dock.read(cx)))
    };
    let to = center("side", cx);
    drag_tab("main", to, &workspace, cx);
    assert_eq!(open(&workspace, cx), ["p", "a", "b", "c", "d"]);
    assert_eq!(sizes(cx), [2, 1], "within it");

    let to = center("right", cx);
    drag_tab("main", to, &workspace, cx);
    assert_eq!(open(&workspace, cx), ["p", "a", "c", "d", "b"], "out of it");
    assert_eq!(sizes(cx), [2], "its group went");

    let to = center("side", cx);
    drag_tab("right", to, &workspace, cx);
    assert_eq!(open(&workspace, cx), ["p", "a", "d", "c", "b"], "into it");
    assert_eq!(sizes(cx), [3]);

    // At the right of the group's pane, but not its edge: beside it.
    let side = drawn_at("side", &workspace, cx);
    let right = gpui::point(side.right() - side.size.width * 0.25, side.center().y);
    drag_tab("side", right, &workspace, cx);
    assert_eq!(sizes(cx), [2, 1]);
}

/// A pane dropped in front of the one with focus takes focus: that one is not
/// drawn any more, and no key would reach the window through it. Dragged by the
/// grip of a group with no bar, it has not taken focus by being pressed.
#[gpui::test]
fn a_pane_dropped_over_the_one_with_focus_takes_focus(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let mut settings = termfiles_ui::settings::Settings::default();
        settings.theme.title_hide_alone = true;
        termfiles_ui::settings::install(cx, settings)
    });
    // Within the window's dock, into a combined tab, and out of one.
    for (from, to, over, dropped) in [
        ("right", "left", "a", "c"),
        ("right", "in", "d", "c"),
        ("in", "left", "a", "d"),
    ] {
        let (workspace, _, cx) = workspace_from(
            cx,
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              { name = "left", tabs = [{ files = { dir = "/", name = "a" } }] },
              { name = "right", tabs = [{ files = { dir = "/", name = "c" } }] },
              { tabs = [{ split = "vertical", children = [
                { name = "in", tabs = [{ files = { dir = "/", name = "d" } }] },
                { tabs = [{ files = { dir = "/", name = "e" } }] },
              ] }] },
            ]
            "#,
        );
        cx.update(|window, _| window.activate_window());
        let id = pane(over, &workspace, cx);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                let pane = workspace.panel(id, cx).expect("a pane");
                workspace.focus_panel(&pane, window, cx)
            })
        });
        redraw(cx);
        let grip = drawn_at(from, &workspace, cx);
        let grip = gpui::point(grip.center().x, grip.top() + px(6.0));
        let at = drawn_at(to, &workspace, cx).center();
        drag_and_release(cx, grip, at, Modifiers::none());
        redraw(cx);
        assert!(!in_view(&workspace, cx).contains(&over.to_string()));
        cx.simulate_keystrokes("ctrl-shift-p");
        assert!(
            cx.update(|_, cx| workspace.read(cx).palette().is_some()),
            "a key reaches the window, {dropped} over {over}"
        );
        cx.simulate_keystrokes("escape");
        assert_eq!(focused(&workspace, cx).as_deref(), Some(dropped));
    }
}

/// At the edge of a combined tab, a tab goes out of it, beside its group.
#[gpui::test]
fn a_tab_dropped_at_the_edge_of_a_combined_tab_goes_beside_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    let main = drawn_at("main", &workspace, cx);
    let edge = gpui::point(main.right() - px(12.0), main.center().y);
    drag_tab("main", edge, &workspace, cx);
    assert_eq!(open(&workspace, cx), ["p", "b", "c", "a"]);
    let outer = cx.update(|_, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    assert_eq!(outer, [2, 1], "the combined tab and `c`, and `a` beside");
    assert_share(share_of("all", &workspace, cx), (0.5, 1.0), "all");
}

/// Onto the tabs of a group on the other side, a tab goes before the one it is
/// let go over.
#[gpui::test]
fn a_tab_is_dropped_on_the_tabs_of_another_dock(cx: &mut TestAppContext) {
    let text = beside().replace(
        r#"{ files = { dir = "/var", name = "d" } }"#,
        r#"{ files = { dir = "/var", name = "d" } }, { files = { dir = "/var", name = "e" } }"#,
    );
    let (workspace, _, cx) = workspace_from(cx, &text);
    let right = drawn_at("right", &workspace, cx);
    let first = right.origin + gpui::point(px(20.0), px(20.0));
    drag_tab("main", first, &workspace, cx);
    assert_eq!(open(&workspace, cx), ["p", "b", "c", "a", "d", "e"]);

    // A whole combined tab too: the first of the outer group.
    drag_tab("all", first, &workspace, cx);
    let outer = cx.update(|_, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    assert_eq!(outer, [1, 4]);
    assert_eq!(open(&workspace, cx), ["c", "p", "b", "a", "d", "e"]);
    assert_eq!(combined(&workspace, cx).len(), 1);
}

/// A combined tab is not dropped into itself, but splits off its group at its
/// edge.
#[gpui::test]
fn a_combined_tab_is_dragged_whole(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    let before = open(&workspace, cx);
    let to = drawn_at("main", &workspace, cx).center();
    drag_tab("all", to, &workspace, cx);
    assert_eq!(open(&workspace, cx), before);
    assert_eq!(combined(&workspace, cx).len(), 1);

    let main = drawn_at("main", &workspace, cx);
    let edge = gpui::point(main.right() - px(12.0), main.center().y);
    drag_tab("all", edge, &workspace, cx);
    let outer = cx.update(|_, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    assert_eq!(outer, [1, 1]);
    assert_eq!(open(&workspace, cx), ["c", "p", "a", "b"]);
}

/// The copy has a pane like each, that go with each other as the first ones do,
/// and none of their names.
#[gpui::test]
fn a_combined_tab_is_duplicated_with_what_joins_its_panes(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    cx.update(|window, _| window.activate_window());
    let main = group("main", &workspace, cx);
    cx.dispatch_action(termfiles_ui::actions::workspace::DuplicateCombinedTab(
        main.into(),
    ));
    redraw(cx);
    assert_eq!(
        open(&workspace, cx),
        ["p", "a", "b", "?", "?", "?", "c"],
        "right after it"
    );
    // Not the panes themselves: one still held does not close what is attached.
    let ids: Vec<EntityId> = cx.update(|_, cx| {
        { workspace.read(cx).all_panels(cx).into_iter() }
            .map(|panel| panel.id())
            .collect()
    });
    let (places, a, b) = (ids[3], ids[4], ids[5]);
    assert_eq!(
        cx.update(|window, cx| Some(workspace.read(cx).focused_panel(window, cx)?.id())),
        Some(a)
    );
    let dirs: Vec<_> = { file_panels(&workspace, cx).into_iter() }
        .map(|files| cx.update(|_, cx| files.read(cx).cwd(cx)))
        .collect();
    assert_eq!(dirs[2..4], dirs[..2], "each where its first is");
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        assert_eq!(workspace.feeds.receivers(places, layout::Feed::Dir), [a]);
        assert_eq!(
            workspace.feeds.receivers(ids[0], layout::Feed::Dir),
            [ids[1]]
        );
    });
    let copy = combined(&workspace, cx).remove(1);
    let widths = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        let groups = tab_groups(copy.read(cx).dock.read(cx));
        let width = |node| workspace.dock_shared.bounds(node).unwrap().size.width;
        width(groups[0]) / (width(groups[0]) + width(groups[1]))
    });
    assert!((widths - 0.2).abs() < 0.02, "{widths}");

    // Its file panes closed, its places go, and the first tab stays.
    close(&workspace, a, cx);
    close(&workspace, b, cx);
    assert_eq!(open(&workspace, cx), ["p", "a", "b", "c"]);
}

/// A combined tab in the one copied is copied too, with what its groups keep.
#[gpui::test]
fn a_combined_tab_is_duplicated_with_those_in_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        tabs = [
          { split = "horizontal", children = [
            { name = "one", tabs = [
              { split = "vertical", children = [
                { name = "in", keep = true, tabs = [{ files = { dir = "/", name = "a" } }] },
                { tabs = [{ files = { dir = "/tmp", name = "b" } }] },
              ] },
            ] },
            { name = "two", tabs = [{ files = { dir = "/usr", name = "c" } }] },
          ] },
        ]
        "#,
    );
    let two = group("two", &workspace, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.duplicate_combined(two, window, cx)
        })
    });
    redraw(cx);
    assert_eq!(open(&workspace, cx), ["a", "b", "c", "?", "?", "?"]);
    assert_eq!(combined(&workspace, cx).len(), 4);
    let kept = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        { workspace.all_groups(cx).into_iter() }
            .filter(|node| workspace.groups.at(*node).is_some_and(|group| group.keep))
            .count()
    });
    assert_eq!(kept, 2, "the first and its copy");
}

/// An immutable group takes no tab from another dock, gives none, and takes no
/// copy of its combined tab.
#[gpui::test]
fn an_immutable_group_keeps_out_what_is_across(cx: &mut TestAppContext) {
    let text = beside().replace(r#"name = "right","#, r#"name = "right", immutable = true,"#);
    let (workspace, _, cx) = workspace_from(cx, &text);
    let before = open(&workspace, cx);
    let to = drawn_at("right", &workspace, cx).center();
    drag_tab("main", to, &workspace, cx);
    assert_eq!(open(&workspace, cx), before, "onto it");
    let to = drawn_at("main", &workspace, cx).center();
    drag_tab("right", to, &workspace, cx);
    assert_eq!(open(&workspace, cx), before, "from it");

    let (main, all) = (group("main", &workspace, cx), group("all", &workspace, cx));
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.groups.set_immutable(all, true);
            workspace.duplicate_combined(main, window, cx);
        })
    });
    redraw(cx);
    assert_eq!(open(&workspace, cx), before, "no copy");
}

/// With its last pane dragged out, a combined tab goes.
#[gpui::test]
fn the_last_pane_dragged_out_closes_the_combined_tab(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &beside());
    for name in ["p", "b"] {
        let id = pane(name, &workspace, cx);
        close(&workspace, id, cx);
    }
    redraw(cx);
    assert_eq!(open(&workspace, cx), ["a", "c", "d"]);
    let to = drawn_at("right", &workspace, cx).center();
    drag_tab("main", to, &workspace, cx);
    assert_eq!(open(&workspace, cx), ["c", "d", "a"]);
    assert!(combined(&workspace, cx).is_empty());
}

/// The lock of the group it is a tab of keeps what is in it; one of a group in
/// it keeps it from being closed.
#[gpui::test]
fn a_lock_reaches_into_a_combined_tab_and_holds_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    let tab = combined(&workspace, cx).remove(0).entity_id();
    let everything = open(&workspace, cx);
    let (all, side) = (group("all", &workspace, cx), group("side", &workspace, cx));
    let a = pane("a", &workspace, cx);
    let toggle = |node, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace.update(cx, |workspace, cx| workspace.toggle_immutable(node, cx))
        });
        redraw(cx);
    };
    toggle(all, cx);
    close(&workspace, a, cx);
    close(&workspace, tab, cx);
    assert_eq!(open(&workspace, cx), everything);

    // From inside, the lock it is under is taken off.
    toggle(side, cx);
    assert!(!cx.update(|_, cx| workspace.read(cx).is_immutable(all, cx)));
    toggle(side, cx);
    close(&workspace, tab, cx);
    assert_eq!(open(&workspace, cx), everything);
    close(&workspace, a, cx);
    assert_eq!(open(&workspace, cx), ["p", "b", "c"]);
}

/// It floats as a pane does, its panes the window's still, and docks again.
#[gpui::test]
fn a_combined_tab_floats_and_docks_again(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    let tab = combined(&workspace, cx).remove(0).entity_id();
    let side = group("side", &workspace, cx);
    cx.dispatch_action(FloatPanel(tab.into()));
    redraw(cx);
    assert_eq!(open(&workspace, cx), ["c", "p", "a", "b"]);
    assert_eq!(group("side", &workspace, cx), side);

    let into = |node, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                let landing = DropLanding {
                    node,
                    placement: None,
                };
                workspace.dock_panel(tab, landing, window, cx)
            })
        });
        redraw(cx);
    };
    into(side, cx);
    assert_eq!(
        open(&workspace, cx),
        ["c", "p", "a", "b"],
        "not into itself"
    );
    let all = group("all", &workspace, cx);
    into(all, cx);
    assert_eq!(cx.update(|_, cx| workspace.read(cx).floating.len()), 0);
    let shown = cx.update(|_, cx| workspace.read(cx).shown_in(all, cx));
    assert_eq!(shown, Some(PanelId::from(tab)));

    // Floating, it goes with its last pane too.
    cx.dispatch_action(FloatPanel(tab.into()));
    for name in ["a", "b"] {
        let pane = pane(name, &workspace, cx);
        close(&workspace, pane, cx);
    }
    assert_eq!(open(&workspace, cx), ["c"]);
    assert_eq!(cx.update(|_, cx| workspace.read(cx).floating.len()), 0);
}

/// One first shown after the window has changed size has its groups at the
/// shares its layout gave them.
#[gpui::test]
fn a_combined_tab_shown_later_fits_the_window_as_it_is_then(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &behind());
    redraw(cx);
    cx.simulate_resize(size(px(800.0), px(600.0)));
    redraw(cx);
    let a = pane("a", &workspace, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            let a = workspace.panel(a, cx).expect("a pane");
            workspace.focus_panel(&a, window, cx)
        })
    });
    redraw(cx);
    let side = drawn_at("side", &workspace, cx);
    let share = f32::from(side.size.width) / 800.0;
    assert!((share - 0.2).abs() < 0.01, "{share}");
}

/// The same with its group hidden until then.
#[gpui::test]
fn a_combined_tab_in_a_hidden_group_fits_the_window_once_shown(cx: &mut TestAppContext) {
    let text = beside().replace(r#"name = "all","#, r#"name = "all", hidden = true,"#);
    let (workspace, _, cx) = workspace_from(cx, &text);
    redraw(cx);
    cx.simulate_resize(size(px(1200.0), px(800.0)));
    redraw(cx);
    assert_eq!(in_view(&workspace, cx), ["d"], "none of the hidden");
    cx.dispatch_action(ToggleGroup {
        group: "all".into(),
    });
    redraw(cx);
    let all = drawn_at("all", &workspace, cx).size.width;
    let side = drawn_at("side", &workspace, cx).size.width;
    assert!((side / all - 0.2).abs() < 0.02, "{side} of {all}");

    // Hidden again, its panes go with it, and come back.
    cx.dispatch_action(ToggleGroup {
        group: "all".into(),
    });
    redraw(cx);
    assert_eq!(in_view(&workspace, cx), ["d"]);
    assert_eq!(open(&workspace, cx).len(), 5, "still open");
}

/// Every group in it hidden, it has no pane to show, and stays.
#[gpui::test]
fn a_combined_tab_stays_with_every_group_in_it_hidden(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    cx.update(|window, _| window.activate_window());
    for group in ["main", "side"] {
        cx.dispatch_action(ToggleGroup {
            group: group.into(),
        });
        redraw(cx);
    }
    let tab = combined(&workspace, cx).remove(0);
    assert!(cx.update(|_, cx| tab.read(cx).front.is_none()));
    assert_eq!(open(&workspace, cx), ["p", "a", "b", "c"]);
    cx.dispatch_action(ToggleGroup {
        group: "main".into(),
    });
    redraw(cx);
    assert_eq!(focused(&workspace, cx).as_deref(), Some("a"));
}

/// With `[theme.title] hide-alone`, a combined tab has its bar though it is the
/// only tab of its group, and those of its groups with one pane have none. So
/// groups combined are seen to be.
#[gpui::test]
fn an_only_combined_tab_has_a_bar_when_alone_ones_are_hidden(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let mut settings = termfiles_ui::settings::Settings::default();
        settings.theme.title_hide_alone = true;
        termfiles_ui::settings::install(cx, settings)
    });
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { name = "two", tabs = [{ files = { dir = "/", name = "a" } }, { files = { dir = "/", name = "b" } }] },
          { name = "one", tabs = [{ files = { dir = "/", name = "c" } }] },
        ]
        "#,
    );
    let tops = |cx: &mut VisualTestContext| {
        ["two", "one"].map(|name| f32::from(drawn_at(name, &workspace, cx).top()))
    };
    let before = tops(cx);
    assert!(cx.debug_bounds("title").is_none(), "none over `c`");
    choose(&["two", "one"], &workspace, cx);
    click_bar("combine", cx);
    assert_eq!(combined(&workspace, cx).len(), 1);
    let bar = cx.debug_bounds("title-rest").expect("the tab's bar");
    for (before, after) in before.into_iter().zip(tops(cx)) {
        assert!(after - before > 30.0, "under the bar: {before} to {after}");
        assert!(f32::from(bar.top()) < after);
    }
}

/// Four groups: `a` and `b` one over the other, `c` with two tabs, and `d`.
const APART: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { size = "20%", split = "vertical", children = [
        { size = "30%", name = "ga", icon = "folder", tabs = [{ files = { dir = "/", name = "a" } }] },
        { name = "gb", tabs = [{ files = { dir = "/", name = "b" } }] },
      ] },
      { size = "50%", name = "gc", tabs = [{ files = { dir = "/", name = "c1" } }, { files = { dir = "/", name = "c2", shown = true } }] },
      { name = "gd", tabs = [{ files = { dir = "/", name = "d" } }] },
    ]
"#;

/// Choose the groups named `names`, in edit mode.
fn choose(names: &[&str], workspace: &Entity<Workspace>, cx: &mut VisualTestContext) {
    if !cx.update(|_, cx| workspace.read(cx).is_editing()) {
        toggle_editing(workspace, cx);
    }
    for name in names {
        let node = group(name, workspace, cx);
        cx.update(|_, cx| {
            workspace.update(cx, |workspace, cx| workspace.toggle_selected(node, cx))
        });
    }
    redraw(cx);
}

/// How wide and tall the group named `name` is drawn, as shares of the window.
fn share_of(name: &str, workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> (f32, f32) {
    let drawn = drawn_at(name, workspace, cx).size;
    let window = cx.update(|window, _| window.viewport_size());
    (drawn.width / window.width, drawn.height / window.height)
}

fn assert_share(got: (f32, f32), want: (f32, f32), what: &str) {
    let near = |got: f32, want: f32| (got - want).abs() < 0.03;
    assert!(
        near(got.0, want.0) && near(got.1, want.1),
        "{what}: {got:?}, not {want:?}"
    );
}

/// The groups chosen become one tab, arranged as they were, names, icons and
/// tabs along, in the place they had; taken apart, all is as it was.
#[gpui::test]
fn chosen_groups_are_combined_and_separated_again(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, APART);
    cx.update(|window, _| window.activate_window());
    let c2 = pane("c2", &workspace, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            let c2 = workspace.panel(c2, cx).expect("a pane");
            workspace.focus_panel(&c2, window, cx)
        })
    });
    let before = saved(&workspace, cx);
    let was = ["ga", "gb", "gc", "gd"].map(|name| share_of(name, &workspace, cx));

    choose(&["gc", "gb", "ga"], &workspace, cx);
    click_bar("combine", cx);
    assert_eq!(open(&workspace, cx), ["a", "b", "c1", "c2", "d"]);
    let tab = combined(&workspace, cx);
    assert_eq!(tab.len(), 1);
    let sizes = cx.update(|_, cx| group_sizes(tab[0].read(cx).dock.read(cx)));
    assert_eq!(sizes, [1, 1, 2]);
    assert_eq!(focused(&workspace, cx).as_deref(), Some("c2"));
    assert_share(share_of("gd", &workspace, cx), was[3], "gd is as it was");
    // Under the tab's own bar, so not as tall as before.
    assert!((share_of("ga", &workspace, cx).0 - was[0].0).abs() < 0.03);
    assert_share(
        (share_of("gc", &workspace, cx).0, 1.0),
        (was[2].0, 1.0),
        "gc",
    );
    let icon = cx.update(|_, cx| {
        let group = workspace.read(cx).named_group("ga", cx).expect("ga");
        group.icon
    });
    assert_eq!(icon.as_deref(), Some("folder"));
    assert!(cx.update(|_, cx| workspace.read(cx).selection(cx).is_empty()));

    let gb = group("gb", &workspace, cx);
    click_control("separate", gb, cx);
    assert!(combined(&workspace, cx).is_empty());
    assert_eq!(open(&workspace, cx), ["a", "b", "c1", "c2", "d"]);
    assert_eq!(focused(&workspace, cx).as_deref(), Some("c2"));
    for (name, was) in ["ga", "gb", "gc", "gd"].into_iter().zip(was) {
        assert_share(share_of(name, &workspace, cx), was, name);
    }
    // The splits as well, all but rounding.
    let after = saved(&workspace, cx);
    let shape = |root: &layout::Node| {
        let mut names = Vec::new();
        let _ = root.each_group("root", &mut |group, at| {
            names.push((
                at.to_string(),
                group.name.clone(),
                group.tabs.len(),
                group.shown,
            ));
            Ok(())
        });
        names
    };
    assert_eq!(shape(&after), shape(&before));
}

/// All of them combined, they fill the window as one tab.
#[gpui::test]
fn every_group_of_the_window_is_combined(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, APART);
    choose(&["ga", "gb", "gc", "gd"], &workspace, cx);
    click_bar("combine", cx);
    assert_eq!(open(&workspace, cx), ["a", "b", "c1", "c2", "d"]);
    let outer = cx.update(|_, cx| tab_groups(workspace.read(cx).dock.read(cx)));
    assert_eq!(outer.len(), 1);
    let drawn = cx.update(|window, cx| {
        let drawn = workspace.read(cx).dock_shared.bounds(outer[0]).unwrap();
        drawn.size.width / window.viewport_size().width
    });
    assert!(drawn > 0.98, "{drawn}");

    // Combined again in it, one is in the other.
    choose(&["gc", "gd"], &workspace, cx);
    click_bar("combine", cx);
    assert_eq!(combined(&workspace, cx).len(), 2);
    assert_eq!(open(&workspace, cx), ["a", "b", "c1", "c2", "d"]);
    let gd = group("gd", &workspace, cx);
    click_control("separate", gd, cx);
    assert_eq!(combined(&workspace, cx).len(), 1, "the innermost");
}

/// One in a combined tab and one outside go into a new tab, where the one
/// outside is; what else is in the first tab stays there, in view.
#[gpui::test]
fn groups_are_combined_across_a_combined_tab(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &beside());
    choose(&["main", "right"], &workspace, cx);
    click_bar("combine", cx);
    assert_eq!(open(&workspace, cx), ["p", "c", "a", "b", "d"]);
    let tabs = combined(&workspace, cx);
    let sizes: Vec<_> = { tabs.iter() }
        .map(|tab| cx.update(|_, cx| group_sizes(tab.read(cx).dock.read(cx))))
        .collect();
    assert_eq!(sizes, [vec![1], vec![2, 1]]);
    assert_eq!(in_view(&workspace, cx), ["p", "a", "d"]);
    // `main` had 56% of the window, and `right` 30%.
    let (main, right) = (
        share_of("main", &workspace, cx).0,
        share_of("right", &workspace, cx).0,
    );
    assert!((main / (main + right) - 56.0 / 86.0).abs() < 0.03);

    // All that is left in it too: it goes.
    choose(&["side", "main"], &workspace, cx);
    click_bar("combine", cx);
    assert_eq!(in_view(&workspace, cx), ["p", "a", "d"]);
    let side = group("side", &workspace, cx);
    let around = cx.update(|_, cx| workspace.read(cx).around_group(side, cx).len());
    assert_eq!(around, 1);
}

/// With every group of a combined tab chosen, and one outside, only the new tab
/// is left; a group in a locked one keeps it from being done.
#[gpui::test]
fn a_whole_combined_tab_is_combined_with_a_group_outside(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &beside());
    let all = group("all", &workspace, cx);
    let lock = |locked: bool, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace.update(cx, |workspace, _| {
                workspace.groups.set_immutable(all, locked)
            })
        });
    };
    lock(true, cx);
    choose(&["side", "main", "right"], &workspace, cx);
    assert!(!cx.update(|_, cx| workspace.read(cx).selection_edit(cx).can_combine));
    lock(false, cx);
    redraw(cx);
    click_bar("combine", cx);
    assert_eq!(open(&workspace, cx), ["c", "p", "a", "b", "d"]);
    let tabs = combined(&workspace, cx);
    assert_eq!(tabs.len(), 1);
    let sizes = cx.update(|_, cx| group_sizes(tabs[0].read(cx).dock.read(cx)));
    assert_eq!(sizes, [1, 2, 1]);
}

/// Beside other tabs, its groups go beside the group those stay in.
#[gpui::test]
fn a_combined_tab_with_other_tabs_beside_it_is_separated_beside_them(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, COMBINED);
    toggle_editing(&workspace, cx);
    let side = group("side", &workspace, cx);
    click_control("separate", side, cx);
    assert!(combined(&workspace, cx).is_empty());
    assert_eq!(open(&workspace, cx), ["c", "p", "a", "b"]);
    assert_share(share_of("all", &workspace, cx), (0.5, 1.0), "all");
    assert_share(share_of("side", &workspace, cx), (0.1, 1.0), "side");
    assert_share(share_of("main", &workspace, cx), (0.4, 1.0), "main");
}

/// A kept group with none, a hidden one and a locked one: the first goes along,
/// the others keep it from being done, or stay hidden.
#[gpui::test]
fn kept_hidden_and_locked_groups_are_combined_as_they_can_be(cx: &mut TestAppContext) {
    let text = APART
        .replace(
            r#"name = "gd", tabs = [{ files = { dir = "/", name = "d" } }]"#,
            r#"name = "gd", keep = true, tabs = []"#,
        )
        .replace(r#"name = "gb","#, r#"name = "gb", immutable = true,"#);
    let (workspace, _, cx) = workspace_from(cx, &text);
    choose(&["gb", "gc"], &workspace, cx);
    let combine = |cx: &mut VisualTestContext| {
        cx.dispatch_action(termfiles_ui::actions::workspace::CombineSelectedGroups);
        redraw(cx);
    };
    combine(cx);
    assert!(combined(&workspace, cx).is_empty(), "one is locked");
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.clear_selection(cx)));

    choose(&["gc", "gd"], &workspace, cx);
    combine(cx);
    let kept = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let workspace = workspace.read(cx);
            let gd = workspace.named_group("gd", cx).expect("still there");
            gd.keep && workspace.holds_only_empty(gd.node, cx)
        })
    };
    assert!(kept(cx));

    // Hidden in it, it comes out hidden.
    cx.dispatch_action(ToggleGroup { group: "gc".into() });
    redraw(cx);
    let gd = group("gd", &workspace, cx);
    click_control("separate", gd, cx);
    assert!(combined(&workspace, cx).is_empty());
    assert!(kept(cx));
    let gc = group("gc", &workspace, cx);
    assert!(cx.update(|_, cx| workspace.read(cx).groups.is_hidden(gc)));
    cx.dispatch_action(ToggleGroup { group: "gc".into() });
    redraw(cx);
    assert_eq!(in_view(&workspace, cx), ["a", "b", "c2"]);
}
