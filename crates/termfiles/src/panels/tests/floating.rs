//! Floating panes: closing one, floating the last docked one, and docking
//! one again by dragging its title bar.

use super::*;

/// Closing a floating pane drops it, and does not go looking for it in the dock.
///
/// The pane was removed from the dock when it floated, so a close that only
/// consults `dock.panel(id)` finds nothing and silently does nothing — the ×
/// on a floating pane did not work at all. A docked pane is kept alongside so
/// that the window survives the close and there is something left to assert.
#[gpui::test]
fn closing_a_floating_pane_removes_it(cx: &mut TestAppContext) {
    init_kit(cx);
    let (host, cx) = cx.add_window_view(|window, cx| {
        let dock = dock_area("float-test", &DropZones::default(), window, cx);
        DockHost { dock }
    });
    let dock = cx.update(|_window, cx| host.read(cx).dock.clone());

    let (workspace, floating) = cx.update(|window, cx| {
        let docked = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
        let floating = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
        let layout = DockLayout::tabs().panel_view(panel_handle(docked.clone()), cx);
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        let workspace = cx.new(|_cx| Workspace {
            palette: None,
            saving: Saving::default(),
            notice: None,
            dock: dock.clone(),
            primary_files: docked.downgrade(),
            floating: vec![FloatingPanel {
                handle: panel_handle(floating.clone()),
                origin: gpui::Point::new(px(0.0), px(0.0)),
                grab: None,
            }],
            before_drop: None,
            drop_zones: DropZones::default(),
            wide_drop: None,
            attachments: Default::default(),
            sends: Default::default(),
            pane_names: Default::default(),
            heard: None,
            pick: None,
            clipboard: None,
            compress_dialog: None,
            settling: None,
            asking_password: None,
            dragging_floating: false,
            held_archives: Default::default(),
            groups: Default::default(),
            dragging: None,
            leaving: None,
            picker: None,
            _cancel_drags: gpui::Subscription::new(|| {}),
        });
        window.refresh();
        (workspace, floating.entity_id())
    });
    cx.run_until_parked();

    // Precondition: one pane afloat over a dock that still holds the other.
    cx.update(|_window, cx| {
        assert_eq!(workspace.read(cx).floating.len(), 1);
        assert!(
            !workspace
                .read(cx)
                .dock
                .read(cx)
                .is_empty(DockPlacement::Center, cx),
            "the docked pane must still be there for the window to live on"
        );
    });

    // Close it the way the × button does.
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.remove_panel(floating, window, cx)
        });
    });
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| workspace.read(cx).floating.len()),
        0,
        "the × on a floating pane drops it from the floating list"
    );
    assert!(
        !cx.update(|_window, cx| workspace
            .read(cx)
            .dock
            .read(cx)
            .is_empty(DockPlacement::Center, cx)),
        "and the docked pane it floated over is untouched"
    );
}

/// Floating the last docked pane leaves the window up.
///
/// The dock's own layout event fires with the dock empty, and a lifecycle
/// rule that looks at the dock alone closes the window right there — before
/// the panel was even pushed onto the floating list, so it took a pane the
/// user had just popped out down with it.
#[gpui::test]
fn floating_the_last_docked_pane_keeps_the_window(cx: &mut TestAppContext) {
    init_kit(cx);
    let (host, cx) = cx.add_window_view(|window, cx| {
        let dock = dock_area("float-test", &DropZones::default(), window, cx);
        DockHost { dock }
    });
    let dock = cx.update(|_window, cx| host.read(cx).dock.clone());

    let workspace = cx.update(|window, cx| {
        let only = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
        let layout = DockLayout::tabs().panel_view(panel_handle(only.clone()), cx);
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        cx.new(|_cx| Workspace {
            palette: None,
            saving: Saving::default(),
            notice: None,
            dock: dock.clone(),
            primary_files: only.downgrade(),
            floating: Vec::new(),
            before_drop: None,
            drop_zones: DropZones::default(),
            wide_drop: None,
            attachments: Default::default(),
            sends: Default::default(),
            pane_names: Default::default(),
            heard: None,
            pick: None,
            clipboard: None,
            compress_dialog: None,
            settling: None,
            asking_password: None,
            dragging_floating: false,
            held_archives: Default::default(),
            groups: Default::default(),
            dragging: None,
            leaving: None,
            picker: None,
            _cancel_drags: gpui::Subscription::new(|| {}),
        })
    });
    cx.run_until_parked();

    // Float the only pane that is docked: the dock empties.
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            let only = workspace.primary_files.entity_id();
            workspace.float_panel(only, window, cx)
        });
    });
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| workspace.read(cx).floating.len()),
        1,
        "the pane floated, so the window must still be alive to draw it"
    );
    assert!(
        cx.update(|_window, cx| workspace
            .read(cx)
            .dock
            .read(cx)
            .is_empty(DockPlacement::Center, cx)),
        "and the dock is now empty, which is the state that used to close the window"
    );
}

// ---- docking a floating pane where the drop named ----

/// The whole gesture, driven through the real pointer.
///
/// Every other drop test hands `dock_panel` a landing that was decided for
/// it, which is exactly the part a real drag has to get right: the title
/// bar's payload has to reach the dock, the dock has to resolve a drop
/// target under the pointer, and the release has to carry it back. So this
/// one simulates the pointer — down on the floating title bar, moves across
/// the dock, up over a group — and asserts the pane ends up in the dock.
/// If the wiring is wrong the pane is still floating at the end.
///
/// Shift is held from the press on, because docking asks for it; the
/// sibling test below covers the release that does not.
#[gpui::test]
fn dragging_a_floating_title_bar_docks_the_pane(cx: &mut TestAppContext) {
    let (workspace, cx) = floating_over_dock(cx);

    let viewport = cx.update(|window, _| window.viewport_size());
    let title = cx
        .debug_bounds("floating-title")
        .expect("the floating pane drew its title bar");
    assert!(
        title.size.width > px(100.0),
        "the title bar spans the floating pane, not a collapsed strip: {title:?}"
    );

    // Drop into the left group — the one the docked pane fills — at a point
    // well away from its edges so the landing is a merge, not a split.
    let target = gpui::Point::new(px(180.0), viewport.height * 0.5);
    let grab = gpui::Point::new(title.origin.x + px(60.0), title.origin.y + px(14.0));

    drag_and_release(cx, grab, target, Modifiers::shift());

    assert!(
        cx.update(|_window, cx| workspace.read(cx).floating.is_empty()),
        "releasing the drag over the dock put the pane back into it"
    );
    let tab_counts = cx.update(|_window, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    assert_eq!(
        tab_counts,
        vec![2, 1],
        "and it merged into the group it was dropped on"
    );
}

/// The same gesture with no Shift: the pane moves and stays afloat.
///
/// Docking is the deliberate act, so a plain release over the dock must
/// leave the pane where it was put. The dock still reports the drop — the
/// modifier decides what the workspace does with that report — and since
/// the drop area is only shown for a Shift-held drag, nothing promised the
/// pane would land at all.
#[gpui::test]
fn releasing_a_floating_drag_without_shift_leaves_it_floating(cx: &mut TestAppContext) {
    let (workspace, cx) = floating_over_dock(cx);

    let viewport = cx.update(|window, _| window.viewport_size());
    let title = cx
        .debug_bounds("floating-title")
        .expect("the floating pane drew its title bar");
    let target = gpui::Point::new(px(180.0), viewport.height * 0.5);
    let grab = gpui::Point::new(title.origin.x + px(60.0), title.origin.y + px(14.0));

    drag_and_release(cx, grab, target, Modifiers::none());

    assert_eq!(
        cx.update(|_window, cx| workspace.read(cx).floating.len()),
        1,
        "a release with no Shift is a move, not a dock"
    );
    let tab_counts = cx.update(|_window, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    assert_eq!(
        tab_counts,
        vec![1, 1],
        "and the dock is untouched: neither group gained a tab"
    );
}

/// A workspace with two docked groups and a floating pane over them.
///
/// Both drop tests want the same screen — a group to aim at, and a pane
/// that a drag can carry — so the fixture is shared and each test supplies
/// only the gesture and its assertion.
pub(super) fn floating_over_dock(
    cx: &mut TestAppContext,
) -> (Entity<Workspace>, &mut VisualTestContext) {
    init_kit(cx);

    let (workspace, cx) = cx.add_window_view(|window, cx| {
        let dock = dock_area("drag-dock-test", &DropZones::default(), window, cx);
        let docked = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
        let other = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
        let floating = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
        dock.update(cx, |dock, cx| {
            let layout = DockLayout::h_split()
                .child(
                    DockLayout::tabs().panel_view(panel_handle(docked.clone()), cx),
                    Some(px(360.0)),
                )
                .child(
                    DockLayout::tabs().panel_view(panel_handle(other.clone()), cx),
                    None,
                );
            dock.set_center(layout, window, cx);
        });
        Workspace {
            palette: None,
            saving: Saving::default(),
            notice: None,
            dock,
            primary_files: docked.downgrade(),
            floating: vec![FloatingPanel {
                handle: panel_handle(floating.clone()),
                origin: gpui::Point::new(px(64.0), px(64.0)),
                grab: None,
            }],
            before_drop: None,
            drop_zones: DropZones::default(),
            wide_drop: None,
            attachments: Default::default(),
            sends: Default::default(),
            pane_names: Default::default(),
            heard: None,
            pick: None,
            clipboard: None,
            compress_dialog: None,
            settling: None,
            asking_password: None,
            dragging_floating: false,
            held_archives: Default::default(),
            groups: Default::default(),
            dragging: None,
            leaving: None,
            picker: None,
            _cancel_drags: cancel_drags_on_escape(window, cx),
        }
    });
    // The subscription is the app's, so the drag has to travel the app's
    // wiring; without this the test would report a failure the app lacks.
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| workspace.watch_dock(window, cx));
    });
    cx.run_until_parked();
    (workspace, cx)
}

/// A drop docks the pane it named, and leaves the floating list.
///
/// This is the last hop of the gesture: the dock's `DragDrop` has already
/// been turned into a [`DropLanding`] by the time it gets here, and what is
/// left to get wrong is which pane leaves the floating list and where it
/// lands. A simulated pointer cannot reach this — the dock's drop event
/// comes from hovering hitboxes a synthetic drag never crosses — so the
/// landing is handed to `dock_panel` directly, which is the call the event
/// handler makes.
#[gpui::test]
fn a_docked_pane_leaves_the_floating_list_and_lands_in_the_named_group(cx: &mut TestAppContext) {
    init_kit(cx);
    let (host, cx) = cx.add_window_view(|window, cx| {
        let dock = dock_area("dock-panel-test", &DropZones::default(), window, cx);
        DockHost { dock }
    });
    let dock = cx.update(|_window, cx| host.read(cx).dock.clone());

    let (docked, floating) = cx.update(|window, cx| {
        let docked = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
        let floating = cx.new(|cx| FilesPanel::new(PathBuf::from("/"), cx));
        let layout = DockLayout::tabs().panel_view(panel_handle(docked.clone()), cx);
        dock.update(cx, |dock, cx| dock.set_center(layout, window, cx));
        (docked, floating)
    });
    cx.run_until_parked();

    let node = cx.update(|_window, cx| {
        tab_groups(dock.read(cx))
            .first()
            .copied()
            .expect("the docked pane's group")
    });

    let workspace = cx.update(|window, cx| {
        let workspace = cx.new(|_cx| Workspace {
            palette: None,
            saving: Saving::default(),
            notice: None,
            dock: dock.clone(),
            primary_files: docked.downgrade(),
            floating: vec![FloatingPanel {
                handle: panel_handle(floating.clone()),
                origin: gpui::Point::new(px(0.0), px(0.0)),
                grab: None,
            }],
            before_drop: None,
            drop_zones: DropZones::default(),
            wide_drop: None,
            attachments: Default::default(),
            sends: Default::default(),
            pane_names: Default::default(),
            heard: None,
            pick: None,
            clipboard: None,
            compress_dialog: None,
            settling: None,
            asking_password: None,
            dragging_floating: false,
            held_archives: Default::default(),
            groups: Default::default(),
            dragging: None,
            leaving: None,
            picker: None,
            _cancel_drags: gpui::Subscription::new(|| {}),
        });
        window.refresh();
        workspace
    });
    cx.run_until_parked();

    // A landing that names a pane which is not afloat is ignored: it must
    // not quietly dock whichever pane happens to be there.
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.dock_panel(
                gpui::EntityId::default(),
                DropLanding {
                    node,
                    placement: None,
                },
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_window, cx| workspace.read(cx).floating.len()),
        1,
        "a drop naming a pane that is not floating leaves it floating"
    );

    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.dock_panel(
                floating.entity_id(),
                DropLanding {
                    node,
                    placement: None,
                },
                window,
                cx,
            );
        });
    });
    cx.run_until_parked();

    assert!(
        cx.update(|_window, cx| workspace.read(cx).floating.is_empty()),
        "the docked pane left the floating list"
    );
    assert_eq!(
        cx.update(|_window, cx| {
            let dock = dock.read(cx);
            tab_groups(dock)
                .into_iter()
                .filter_map(|node| active_panel_of(dock, node))
                .collect::<Vec<_>>()
        }),
        vec![PanelId::from(floating.entity_id())],
        "and it is now the group's displayed tab, merged in beside the docked pane"
    );
    let tab_counts = cx.update(|_window, cx| group_sizes(dock.read(cx)));
    assert_eq!(
        tab_counts,
        vec![2],
        "it merged into the named group rather than opening a new one"
    );
}
