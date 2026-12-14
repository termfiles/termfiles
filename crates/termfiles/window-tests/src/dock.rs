//! The dock: opening a tab, and dropping a pane onto a group or its edge,
//! without switching the tab a group the user did not touch shows.

use super::*;

/// A stand-in pane: enough of a panel for the dock to register, name and
/// focus, with a display name so a test can tell them apart.
struct Stub {
    name: &'static str,
    focus: FocusHandle,
}

impl Stub {
    fn new(name: &'static str, cx: &mut Context<Self>) -> Self {
        Self {
            name,
            focus: cx.focus_handle(),
        }
    }
}

impl EventEmitter<PanelEvent> for Stub {}

impl Focusable for Stub {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for Stub {
    fn panel_name(&self) -> &'static str {
        self.name
    }
}

impl ComponentPanel for Stub {}

impl Render for Stub {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child(self.name)
    }
}

/// Which tab each group in the center tree is displaying, left to right.
///
/// Read straight out of the layout, because that is what the bug moved and
/// it is invisible in the group that was used — only the untouched group
/// shows it.
fn displayed_tabs(dock: &DockArea, cx: &App) -> Vec<Option<&'static str>> {
    let Some(tree) = dock.layout(DockPlacement::Center) else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    tree.root().walk(&mut |node| {
        if let PaneRef::Tabs { panels, active_ix } = node.kind() {
            let active = panels
                .get(active_ix)
                .and_then(|panel| dock.panel(*panel))
                .and_then(|view| view.view().downcast::<Stub>().ok())
                .map(|stub| stub.read(cx).name);
            groups.push(active);
        }
    });
    groups
}

/// The tab group whose first panel is the stub named `name`.
///
/// A drop's destination is a node, and a test has to name the one it means
/// to check — the group holding the pane that was dropped on.
fn group_of_named(dock: &DockArea, name: &'static str, cx: &App) -> Option<NodeId> {
    let tree = dock.layout(DockPlacement::Center)?;
    let mut found = None;
    tree.root().walk(&mut |node| {
        if found.is_none()
            && let PaneRef::Tabs { panels, .. } = node.kind()
            && let Some(stub) = panels
                .first()
                .and_then(|panel| dock.panel(*panel))
                .and_then(|view| view.view().downcast::<Stub>().ok())
            && stub.read(cx).name == name
        {
            found = Some(node.id());
        }
    });
    found
}

/// Adding a tab to one group leaves every other group on the tab it showed.
///
/// The regression this guards is invisible in the group that was used, and
/// it needs that group to be showing something other than its *last* tab.
/// `add_panel_view` inserts into the first group with `activate: true`
/// before the panel is moved to where it was asked for; the move takes the
/// panel back out but leaves the index where the insert put it, and only
/// then does normalization clamp it. With one tab the clamp lands on the
/// same tab and nothing shows; with two, the group the user was not touching
/// flips to its second tab.
#[gpui::test]
fn opening_a_tab_elsewhere_leaves_the_other_group_displayed(cx: &mut TestAppContext) {
    init_kit(cx);
    let (host, cx) = cx.add_window_view(|window, cx| {
        let dock = dock_area("tab-test", &DockShared::default(), window, cx);
        DockHost { dock }
    });
    let dock = cx.update(|_window, cx| host.read(cx).dock.clone());
    cx.run_until_parked();

    // Left group: two tabs, showing the first. Right group: one tab.
    let (_first, _second, right) = cx.update(|window, cx| {
        let first = cx.new(|cx| Stub::new("first", cx));
        let second = cx.new(|cx| Stub::new("second", cx));
        let right = cx.new(|cx| Stub::new("right", cx));
        let layout = DockLayout::h_split()
            .child(
                DockLayout::tabs()
                    .panel_view(panel_handle(first.clone()), cx)
                    .panel_view(panel_handle(second.clone()), cx),
                None,
            )
            .child(
                DockLayout::tabs().panel_view(panel_handle(right.clone()), cx),
                None,
            );
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        (first, second, right)
    });
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_window, cx| displayed_tabs(dock.read(cx), cx)),
        vec![Some("first"), Some("right")],
        "each group starts on its own first tab"
    );

    // Add a tab to the *right* group, then look at the left one again.
    cx.update(|window, cx| {
        let right_group = dock
            .read(cx)
            .layout(DockPlacement::Center)
            .and_then(|tree| tree.find_panel_node(PanelId::from(right.entity_id())))
            .expect("the right pane's group");
        let third = cx.new(|cx| Stub::new("third", cx));
        dock.update(cx, |dock, cx| {
            insert_panel(
                dock,
                panel_handle(third),
                Some(DropLanding {
                    node: right_group,
                    placement: None,
                }),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| displayed_tabs(dock.read(cx), cx)),
        vec![Some("first"), Some("third")],
        "the group the tab was added to shows it, and the other keeps its own"
    );
}

// ---- dropping a floating pane back into the dock ----

/// A landing with no edge merges the pane into that group as a tab.
///
/// This is the plain case of dropping onto a pane that is already docked,
/// and it must land in *that* group: the dock reports the node, and a merge
/// that ignored it would fall back to the last group instead.
#[gpui::test]
fn a_drop_onto_a_group_lands_in_it(cx: &mut TestAppContext) {
    init_kit(cx);
    let (host, cx) = cx.add_window_view(|window, cx| {
        let dock = dock_area("drop-test", &DockShared::default(), window, cx);
        DockHost { dock }
    });
    let dock = cx.update(|_window, cx| host.read(cx).dock.clone());
    cx.run_until_parked();

    // Two groups, so "the group the drop named" is distinguishable from
    // "the last one".
    cx.update(|window, cx| {
        let left = cx.new(|cx| Stub::new("left", cx));
        let right = cx.new(|cx| Stub::new("right", cx));
        let layout = DockLayout::h_split()
            .child(
                DockLayout::tabs().panel_view(panel_handle(left.clone()), cx),
                None,
            )
            .child(
                DockLayout::tabs().panel_view(panel_handle(right.clone()), cx),
                None,
            );
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
    });
    cx.run_until_parked();

    cx.update(|window, cx| {
        let left_group = group_of_named(dock.read(cx), "left", cx).expect("the left pane's group");

        let dropped = cx.new(|cx| Stub::new("dropped", cx));
        dock.update(cx, |dock, cx| {
            insert_panel(
                dock,
                panel_handle(dropped),
                Some(DropLanding {
                    node: left_group,
                    placement: None,
                }),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    // The left group now holds two tabs and shows the pane that was dropped
    // into it; the right group is untouched and no third group appeared.
    assert_eq!(
        cx.update(|_window, cx| displayed_tabs(dock.read(cx), cx)),
        vec![Some("dropped"), Some("right")],
        "the drop is displayed in the group it landed on, and the other keeps its own"
    );
    let tab_counts = cx.update(|_window, cx| group_sizes(dock.read(cx)));
    assert_eq!(
        tab_counts,
        vec![2, 1],
        "the pane joined the named group rather than opening a new one"
    );
}

/// A landing on an edge splits a *new* group off in that direction.
#[gpui::test]
fn a_drop_on_an_edge_splits_a_new_group(cx: &mut TestAppContext) {
    init_kit(cx);
    let (host, cx) = cx.add_window_view(|window, cx| {
        let dock = dock_area("drop-test", &DockShared::default(), window, cx);
        DockHost { dock }
    });
    let dock = cx.update(|_window, cx| host.read(cx).dock.clone());
    cx.run_until_parked();

    cx.update(|window, cx| {
        let only = cx.new(|cx| Stub::new("only", cx));
        let layout = DockLayout::tabs().panel_view(panel_handle(only.clone()), cx);
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
    });
    cx.run_until_parked();

    cx.update(|window, cx| {
        let node = tab_groups(dock.read(cx))
            .first()
            .copied()
            .expect("the only group");

        let dropped = cx.new(|cx| Stub::new("dropped", cx));
        dock.update(cx, |dock, cx| {
            insert_panel(
                dock,
                panel_handle(dropped),
                Some(DropLanding {
                    node,
                    placement: Some(Placement::Right),
                }),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    let tab_counts = cx.update(|_window, cx| group_sizes(dock.read(cx)));
    assert_eq!(
        tab_counts,
        vec![1, 1],
        "an edge drop makes a second group rather than another tab"
    );
}

/// An edge drop elsewhere leaves the first group on the tab it showed.
///
/// The same stray activation `add_panel_view` makes for a new tab applies
/// to a split too, so a drop onto the right group's edge must not flip the
/// left group to its second tab.
#[gpui::test]
fn an_edge_drop_elsewhere_leaves_the_first_group_displayed(cx: &mut TestAppContext) {
    init_kit(cx);
    let (host, cx) = cx.add_window_view(|window, cx| {
        let dock = dock_area("edge-drop-test", &DockShared::default(), window, cx);
        DockHost { dock }
    });
    let dock = cx.update(|_window, cx| host.read(cx).dock.clone());
    cx.run_until_parked();

    cx.update(|window, cx| {
        let first = cx.new(|cx| Stub::new("first", cx));
        let second = cx.new(|cx| Stub::new("second", cx));
        let right = cx.new(|cx| Stub::new("right", cx));
        let layout = DockLayout::h_split()
            .child(
                DockLayout::tabs()
                    .panel_view(panel_handle(first), cx)
                    .panel_view(panel_handle(second), cx),
                None,
            )
            .child(DockLayout::tabs().panel_view(panel_handle(right), cx), None);
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
    });
    cx.run_until_parked();

    cx.update(|window, cx| {
        let node = group_of_named(dock.read(cx), "right", cx).expect("the right group");
        let dropped = cx.new(|cx| Stub::new("dropped", cx));
        dock.update(cx, |dock, cx| {
            insert_panel(
                dock,
                panel_handle(dropped),
                Some(DropLanding {
                    node,
                    placement: Some(Placement::Bottom),
                }),
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| displayed_tabs(dock.read(cx), cx)),
        vec![Some("first"), Some("right"), Some("dropped")],
        "the untouched group keeps its tab, and the drop gets a group of its own"
    );
}
