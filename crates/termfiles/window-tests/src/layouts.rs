//! A workspace built from a layout: the panes it names, where they go,
//! and how big.

use super::*;
use gpui_kit::component::dock::PaneRef;
use termfiles_protocol::layout;

/// Every split's child sizes in the tree, in pre-order.
fn split_sizes(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Vec<Option<f32>>> {
    cx.update(|_window, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        let mut found = Vec::new();
        if let Some(tree) = dock.layout(DockPlacement::Center) {
            tree.root().walk(&mut |node| {
                if let PaneRef::Split { sizes, .. } = node.kind() {
                    found.push(sizes.iter().map(|size| size.map(f32::from)).collect());
                }
            });
        }
        found
    })
}

/// A nested split's percentage is a share of its own part, not of
/// the window: 50% of the 75% the root left it.
///
/// The dock folds a split nested in the same direction into its
/// parent, so the tree ends up as one split of three — which is why
/// the percentages are resolved into pixels before the dock sees
/// them: by then the nesting they were relative to no longer exists.
#[gpui::test]
fn a_nested_percentage_is_a_share_of_its_parent(cx: &mut TestAppContext) {
    let (workspace, (width, _), cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { size = "25%", tabs = [{ files = { dir = "/" } }] },
          { split = "horizontal", children = [
              { size = "50%", tabs = [{ files = { dir = "/" } }] },
              { tabs = [{ files = { dir = "/" } }] },
          ] },
        ]
        "#,
    );
    let sizes = split_sizes(&workspace, cx);
    assert_eq!(sizes.len(), 1, "the nested split folded into the root");
    let close = |got: Option<f32>, want: f32| got.is_some_and(|got| (got - want).abs() < 0.5);
    let [first, second, third] = sizes[0][..] else {
        panic!("three children: {sizes:?}");
    };
    assert!(close(first, width * 0.25), "{sizes:?} in {width}px");
    assert!(close(second, width * 0.75 * 0.5), "{sizes:?} in {width}px");
    assert_eq!(third, None, "an unsized child takes what is left");
    assert_eq!(
        cx.update(|_window, cx| group_sizes(workspace.read(cx).dock.read(cx))),
        vec![1, 1, 1],
        "three tab groups, one pane each"
    );
}

/// A tab group holds every tab it lists, in order, and a file pane
/// opens in the directory the layout gave it.
#[gpui::test]
fn a_tab_group_holds_its_tabs_in_the_given_directories(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        tabs = [{ files = { dir = "/tmp" } }, { files = { dir = "/" } }]
        "#,
    );
    assert_eq!(
        cx.update(|_window, cx| group_sizes(workspace.read(cx).dock.read(cx))),
        vec![2]
    );
    let dir = cx.update(|_window, cx| {
        workspace
            .read(cx)
            .primary_files
            .upgrade()
            .map(|files| files.read(cx).cwd(cx))
    });
    assert_eq!(dir, Some(PathBuf::from("/tmp")), "the first file pane");
}

/// A layout's file pane shows its rows as the layout says, the rest as
/// `[files]` does, and saved, the layout keeps what then differs from
/// `[files]`.
#[gpui::test]
fn a_layout_file_pane_starts_and_saves_as_it_shows_its_rows(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        tabs = [{ files = { dir = "/", sort = { by = "size" }, columns = ["modified"] } }]
        "#,
    );
    let files = cx.update(|_window, cx| workspace.read(cx).primary_files.upgrade());
    let files = files.expect("a file pane");
    let shown = cx.update(|_window, cx| files.read(cx).view_options(cx));
    let only_time = termfiles_files_protocol::Columns {
        size: false,
        modified: true,
    };
    assert_eq!(shown.sort.key, termfiles_files_protocol::SortKey::Size);
    assert_eq!(shown.columns, only_time);
    assert!(!shown.show_hidden, "as [files] has it");

    files.update(cx, |files, cx| {
        files.set_view_options(
            termfiles_files_protocol::ViewOptions {
                arrangement: termfiles_files_protocol::Arrangement::Grid,
                show_hidden: true,
                ..shown
            },
            cx,
        )
    });
    let root = cx.update(|_window, cx| workspace.read(cx).layout_root(cx));
    let Some(layout::Node::Tabs(group)) = root else {
        panic!("one group: {root:?}");
    };
    let layout::Pane::Files { view, .. } = &group.tabs[0].pane().expect("a pane").pane else {
        panic!("a file pane: {:?}", group.tabs[0]);
    };
    assert_eq!(
        *view,
        layout::FilesView {
            arrangement: Some(termfiles_files_protocol::Arrangement::Grid),
            show_hidden: Some(true),
            sort_by: Some(termfiles_files_protocol::SortKey::Size),
            sort_reverse: None,
            columns: Some(only_time),
            preview: None,
        }
    );
}

/// With a terminal in the layout, focus starts on it.
#[gpui::test]
fn focus_starts_on_the_first_terminal(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ terminal = { dir = "/", shell = "@cat@" } }] },
        ]
        "#,
    );
    let focused_on_terminal = cx.update(|window, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        let tree = dock.layout(DockPlacement::Center).expect("a center tree");
        let mut terminal_focused = false;
        tree.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, .. } = node.kind() {
                for panel in panels {
                    if let Some(view) = dock.panel(*panel)
                        && let Ok(terminal) = view.view().downcast::<TerminalPanel>()
                    {
                        terminal_focused |= terminal.read(cx).focus.is_focused(window);
                    }
                }
            }
        });
        terminal_focused
    });
    assert!(focused_on_terminal);
}

/// The root split's slots as drawn, each as a share of the window's
/// width in percent.
fn drawn_shares(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<f32> {
    cx.update(|window, cx| {
        let width = f32::from(window.viewport_size().width);
        match workspace.read(cx).dock.read(cx).dump(cx).center.info {
            gpui_kit::component::dock::PanelInfo::Stack { sizes, .. } => sizes
                .iter()
                .map(|size| f32::from(*size) / width * 100.0)
                .collect(),
            _ => Vec::new(),
        }
    })
}

fn close(workspace: &Entity<Workspace>, panel: EntityId, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.remove_panel(panel, window, cx)
        })
    });
    cx.run_until_parked();
}

fn assert_shares(got: &[f32], want: &[f32]) {
    assert!(
        got.len() == want.len()
            && got
                .iter()
                .zip(want)
                .all(|(got, want)| (got - want).abs() < 0.5),
        "drawn at {got:?}%, wanted {want:?}%"
    );
}

/// Three file panes at 10%, 30% and the rest.
const THREE: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { size = "10%", tabs = [{ files = { dir = "/" } }] },
      { size = "30%", tabs = [{ files = { dir = "/" } }] },
      { tabs = [{ files = { dir = "/" } }] },
    ]
"#;

/// A closed group's space goes to the group just before it, and the
/// others stay as they were.
#[gpui::test]
fn a_closed_group_gives_its_space_to_the_one_before(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, THREE);
    assert_shares(&drawn_shares(&workspace, cx), &[10.0, 30.0, 60.0]);
    let panels = group_panels(&workspace, cx);
    close(&workspace, panels[1], cx);
    assert_shares(&drawn_shares(&workspace, cx), &[40.0, 60.0]);
}

#[gpui::test]
fn a_closed_last_group_gives_its_space_to_the_one_before(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, THREE);
    let panels = group_panels(&workspace, cx);
    close(&workspace, panels[2], cx);
    assert_shares(&drawn_shares(&workspace, cx), &[10.0, 90.0]);
}

/// The first group has nothing before it, so the one after takes it.
#[gpui::test]
fn a_closed_first_group_gives_its_space_to_the_one_after(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, THREE);
    let panels = group_panels(&workspace, cx);
    close(&workspace, panels[0], cx);
    assert_shares(&drawn_shares(&workspace, cx), &[40.0, 60.0]);
}

/// Opening a pane splits the last group; closing it puts the window
/// back as it was.
#[gpui::test]
fn closing_a_new_pane_undoes_opening_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, THREE);
    let before = group_panels(&workspace, cx);
    let words = ["action".to_string(), "workspace::NewFiles".to_string()];
    let reply = cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.handle_message(&words, window, cx)
        })
    });
    assert_eq!(reply, Ok(String::new()));
    cx.run_until_parked();
    assert_shares(&drawn_shares(&workspace, cx), &[10.0, 30.0, 30.0, 30.0]);

    let opened = group_panels(&workspace, cx)
        .into_iter()
        .find(|panel| !before.contains(panel))
        .expect("a new group");
    close(&workspace, opened, cx);
    assert_shares(&drawn_shares(&workspace, cx), &[10.0, 30.0, 60.0]);
}

/// Move `panel` as a tab dropped on `target` does: the workspace
/// measures as the drag is released, then the dock moves the panel
/// itself and reports it with a layout event.
fn drop_on(
    workspace: &Entity<Workspace>,
    panel: EntityId,
    target: impl FnOnce(&DockArea) -> InsertTarget,
    cx: &mut VisualTestContext,
) {
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            let shares = Shares::measure(workspace.dock.read(cx), cx);
            workspace.drag.before_drop = vec![(workspace.dock.clone(), shares)];
            let target = target(workspace.dock.read(cx));
            workspace.dock.update(cx, |dock, cx| {
                dock.move_panel(PanelId::from(panel), target, window, cx)
            });
        })
    });
    cx.run_until_parked();
}

fn split_target(group: usize, placement: Placement) -> impl FnOnce(&DockArea) -> InsertTarget {
    move |dock| InsertTarget::Split {
        node: tab_groups(dock)[group],
        placement,
        size: None,
    }
}

/// A pane dragged into another group as a tab leaves no group behind,
/// and its space goes to the group before it, as closing it would.
#[gpui::test]
fn a_group_emptied_by_a_drag_gives_its_space_on(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, THREE);
    let panels = group_panels(&workspace, cx);
    drop_on(
        &workspace,
        panels[0],
        |dock| InsertTarget::Tabs {
            node: tab_groups(dock)[2],
            ix: None,
            activate: true,
        },
        cx,
    );
    assert_shares(&drawn_shares(&workspace, cx), &[40.0, 60.0]);
}

/// Dragged to another group's edge, the pane's old space goes to its
/// neighbour, and the group it lands beside is split in two.
#[gpui::test]
fn a_pane_dragged_to_an_edge_splits_its_new_neighbour(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, THREE);
    let panels = group_panels(&workspace, cx);
    drop_on(&workspace, panels[0], split_target(2, Placement::Right), cx);
    assert_shares(&drawn_shares(&workspace, cx), &[40.0, 30.0, 30.0]);
}

/// When the neighbour that inherits the space is the one split, it is
/// the inherited space that is split.
#[gpui::test]
fn a_pane_dragged_beside_its_heir_splits_what_it_left(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, THREE);
    let panels = group_panels(&workspace, cx);
    drop_on(&workspace, panels[2], split_target(1, Placement::Left), cx);
    assert_shares(&drawn_shares(&workspace, cx), &[10.0, 45.0, 45.0]);
}

/// Dragged below a group, the pane shares that group's column, and the
/// row it left closes up as if it had been closed.
#[gpui::test]
fn a_pane_dragged_below_a_group_shares_its_column(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, THREE);
    let panels = group_panels(&workspace, cx);
    drop_on(
        &workspace,
        panels[1],
        split_target(0, Placement::Bottom),
        cx,
    );
    assert_shares(&drawn_shares(&workspace, cx), &[40.0, 60.0]);
}

/// Dragging the last pane into the middle group as a tab and back out to
/// its right edge returns to the same sizes, however many times.
#[gpui::test]
fn a_pane_dragged_away_and_back_settles(cx: &mut TestAppContext) {
    for layout in [
        THREE,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ files = { dir = "/" } }] },
        ]
        "#,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { size = 360, tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ files = { dir = "/" } }] },
        ]
        "#,
    ] {
        let (workspace, _, cx) = workspace_from(cx, layout);
        if group_panels(&workspace, cx).len() == 2 {
            let words = ["action".to_string(), "workspace::NewFiles".to_string()];
            cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.handle_message(&words, window, cx)
                })
            })
            .expect("opened");
            cx.run_until_parked();
        }
        let panels = group_panels(&workspace, cx);
        let mut seen = vec![drawn_shares(&workspace, cx)];
        for _ in 0..3 {
            drop_on(
                &workspace,
                panels[2],
                |dock| InsertTarget::Tabs {
                    node: tab_groups(dock)[1],
                    ix: None,
                    activate: true,
                },
                cx,
            );
            seen.push(drawn_shares(&workspace, cx));
            drop_on(&workspace, panels[2], split_target(1, Placement::Right), cx);
            seen.push(drawn_shares(&workspace, cx));
        }
        assert_shares(&seen[2], &seen[4]);
        assert_shares(&seen[4], &seen[6]);
    }
}

/// Dragged below the middle group and back to its right edge, the last
/// pane ends up where it started, however many times.
///
/// Going back dissolves the column the pane had made, and the dock
/// leaves the row's sizes adding up to less than the window; the
/// workspace sets them from what was drawn before the drop.
#[gpui::test]
fn a_pane_dragged_below_and_back_settles(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, THREE);
    let panels = group_panels(&workspace, cx);
    for _ in 0..3 {
        drop_on(
            &workspace,
            panels[2],
            split_target(1, Placement::Bottom),
            cx,
        );
        assert_shares(&drawn_shares(&workspace, cx), &[10.0, 90.0]);
        drop_on(&workspace, panels[2], split_target(1, Placement::Right), cx);
        assert_shares(&drawn_shares(&workspace, cx), &[10.0, 45.0, 45.0]);
    }
}

/// Closing a tab leaves its group, and so every slot, where it is.
#[gpui::test]
fn closing_a_tab_leaves_the_sizes_alone(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { size = "10%", tabs = [{ files = { dir = "/" } }, { files = { dir = "/" } }] },
          { tabs = [{ files = { dir = "/" } }] },
        ]
        "#,
    );
    let panels = group_panels(&workspace, cx);
    close(&workspace, panels[0], cx);
    assert_eq!(group_panels(&workspace, cx).len(), 2);
    assert_shares(&drawn_shares(&workspace, cx), &[10.0, 90.0]);
}

mod wide_drops {
    //! A tab dragged by the real pointer onto a group in a split: near
    //! the group's outer edge it lands beside the whole split, further
    //! in beside the group alone.

    use super::*;
    use gpui::{Axis, Bounds, Pixels, Point};
    use gpui_kit::component::dock::PaneNode;

    /// A file pane left of a split of two.
    const SPLIT: &str = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { split = "vertical", children = [
              { tabs = [{ files = { dir = "/" } }] },
              { tabs = [{ files = { dir = "/" } }] },
          ] },
        ]
    "#;

    /// The dock's tree, written out with each group as the name of its
    /// panel: `H(a, V(b, c))`.
    fn shape(
        workspace: &Entity<Workspace>,
        names: &[(EntityId, &str)],
        cx: &mut VisualTestContext,
    ) -> String {
        fn write(node: &PaneNode, dock: &DockArea, names: &[(EntityId, &str)]) -> String {
            match node.kind() {
                PaneRef::Tabs { panels, .. } => panels
                    .iter()
                    .map(|panel| {
                        let view = dock.panel(*panel).map(|handle| handle.view().entity_id());
                        names
                            .iter()
                            .find(|(id, _)| Some(*id) == view)
                            .map_or("?", |(_, name)| name)
                    })
                    .collect::<Vec<_>>()
                    .join("+"),
                PaneRef::Split { axis, children, .. } => format!(
                    "{}({})",
                    if axis == Axis::Horizontal { "H" } else { "V" },
                    children
                        .iter()
                        .map(|child| write(child, dock, names))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            }
        }
        cx.update(|_window, cx| {
            let dock = workspace.read(cx).dock.read(cx);
            let tree = dock.layout(DockPlacement::Center).expect("a center");
            write(tree.root(), dock, names)
        })
    }

    /// Where each group was drawn, in reading order.
    fn group_bounds(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<Bounds<Pixels>> {
        cx.update(|_window, cx| {
            let workspace = workspace.read(cx);
            tab_groups(workspace.dock.read(cx))
                .into_iter()
                .map(|node| workspace.dock_shared.bounds(node).expect("drawn"))
                .collect()
        })
    }

    /// A point on the tab of `group`, near the left of its title bar,
    /// level with the title-bar controls of whichever group's × was
    /// found.
    fn first_tab(
        group: Bounds<Pixels>,
        groups: &[Bounds<Pixels>],
        cx: &mut VisualTestContext,
    ) -> Point<Pixels> {
        let close = cx.debug_bounds("title-close").expect("a tab drawn");
        let own = groups
            .iter()
            .find(|bounds| bounds.contains(&close.center()))
            .expect("the × is in a group");
        group.origin + Point::new(px(24.0), close.center().y - own.top())
    }

    /// Drag group `from`'s tab to `to` within the split's top group.
    fn drag_to(
        workspace: &Entity<Workspace>,
        to: impl FnOnce(Bounds<Pixels>) -> Point<Pixels>,
        cx: &mut VisualTestContext,
    ) {
        let groups = group_bounds(workspace, cx);
        let grab = first_tab(groups[0], &groups, cx);
        drag_and_release(cx, grab, to(groups[1]), Modifiers::none());
    }

    fn names(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<(EntityId, &'static str)> {
        group_panels(workspace, cx)
            .into_iter()
            .zip(["a", "b", "c"])
            .collect()
    }

    #[gpui::test]
    fn at_the_outer_edge_a_pane_lands_beside_the_split(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, SPLIT);
        let names = names(&workspace, cx);
        assert_eq!(shape(&workspace, &names, cx), "H(a, V(b, c))");

        drag_to(
            &workspace,
            |top| Point::new(top.right() - px(4.0), top.center().y),
            cx,
        );
        assert_eq!(shape(&workspace, &names, cx), "H(V(b, c), a)");
        assert_eq!(
            cx.update(|_window, cx| workspace.read(cx).drag.wide),
            None,
            "nothing left shown"
        );
    }

    #[gpui::test]
    fn further_in_a_pane_lands_beside_the_group(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, SPLIT);
        let names = names(&workspace, cx);
        drag_to(
            &workspace,
            |top| Point::new(top.right() - top.size.width * 0.25, top.center().y),
            cx,
        );
        assert_eq!(shape(&workspace, &names, cx), "H(V(H(b, a), c))");
    }

    /// A floating pane docked with Shift lands beside the split too.
    #[gpui::test]
    fn a_floating_pane_docks_beside_the_split(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, SPLIT);
        let names = names(&workspace, cx);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.float_panel(names[0].0, window, cx)
            })
        });
        cx.run_until_parked();
        assert_eq!(shape(&workspace, &names, cx), "H(V(b, c))");

        let grab = cx
            .debug_bounds("floating-title")
            .expect("a floating title")
            .center();
        let top = group_bounds(&workspace, cx)[0];
        let to = Point::new(top.right() - px(4.0), top.center().y);
        drag_and_release(cx, grab, to, Modifiers::shift());
        assert_eq!(shape(&workspace, &names, cx), "H(V(b, c), a)");
    }

    /// While the pointer is in the band, the wide zone is shown and the
    /// group's own is not; away from it, the other way round.
    #[gpui::test]
    fn the_wide_zone_shows_only_in_the_band(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, SPLIT);
        let groups = group_bounds(&workspace, cx);
        let grab = first_tab(groups[0], &groups, cx);
        let top = groups[1];
        let split = top.union(&groups[2]);

        cx.simulate_mouse_down(grab, MouseButton::Left, Modifiers::none());
        let move_to = |at: Point<Pixels>, cx: &mut VisualTestContext| {
            cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
            cx.run_until_parked();
        };
        move_to(grab + Point::new(px(8.0), px(8.0)), cx);
        move_to(Point::new(top.right() - px(4.0), top.center().y), cx);
        let shown = cx.update(|_window, cx| {
            let workspace = workspace.read(cx);
            (
                workspace.drag.wide.map(|(wide, _)| wide.zone),
                workspace.dock_shared.wide_shown(),
            )
        });
        let half = Bounds::new(
            Point::new(split.center().x, split.top()),
            gpui::size(split.size.width / 2.0, split.size.height),
        );
        assert_eq!(shown, (Some(half), true), "the right half of the split");

        move_to(top.center(), cx);
        let shown = cx.update(|_window, cx| {
            let workspace = workspace.read(cx);
            (
                workspace.drag.wide.is_some(),
                workspace.dock_shared.wide_shown(),
            )
        });
        assert_eq!(shown, (false, false));
        cx.simulate_mouse_up(top.center(), MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }
}
