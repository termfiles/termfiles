use super::chrome::{
    HOST_DRAG_SESSION, dock_area, docked_title_suffix, drop_indicator_visible,
    floating_title_suffix,
};
use super::files::FilesPanel;
use super::saving::Saving;
use super::shares::Shares;
use super::terminal::{TerminalMoved, TerminalPanel, grid_for, shell_label};
use super::wide_drop::DropZones;
use super::workspace::{
    DropLanding, FloatingPanel, Workspace, active_panel_of, insert_panel, tab_groups,
};
use crate::actions::terminal::{Copy, SelectAll};
use crate::actions::workspace::{ClosePanel, FloatPanel};
use crate::settings::Theme;
use gpui::{
    App, AppContext, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use gpui_kit::base::Placement;
use gpui_kit::component::dock::{
    BasePanel, DockArea, DockLayout, DockPlacement, InsertTarget, NodeId, PaneRef,
    Panel as ComponentPanel, PanelEvent, PanelId, panel_handle,
};
use std::path::PathBuf;
use termfiles_terminal::metrics::CellMetrics;

/// Set the app up the way it starts: gpui-kit's globals (its chrome reads
/// them while it lays itself out, and the draw panics without them) and
/// the built-in keymap, so a simulated keystroke resolves as a real one.
fn init_kit(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        crate::keymap::install(&[], cx).expect("no layout rows to fail");
    });
}

/// A tab shows the program's own name, not the path it was found at.
#[test]
fn a_shell_is_labelled_by_its_program_name() {
    assert_eq!(shell_label("/bin/bash"), "bash");
    assert_eq!(shell_label("/run/current-system/sw/bin/fish"), "fish");
    // A bare name has no directory to strip, and no name to fall back to.
    assert_eq!(shell_label("bash"), "bash");
    assert_eq!(shell_label("/"), "/");
}

/// A cell grid derived from an area is the floor of the area over the cell
/// size, and never zero: the child is asked for at least one cell even in a
/// pane narrower than one.
#[test]
fn the_grid_is_the_area_over_the_cell() {
    let metrics = CellMetrics {
        advance: px(8.0),
        line_height: px(16.0),
    };
    let grid = grid_for(
        &metrics,
        gpui::Bounds {
            origin: gpui::Point::default(),
            size: size(px(800.0), px(400.0)),
        },
    );
    assert_eq!((grid.cols, grid.rows), (100, 25));
}

/// A partial cell is not a cell: the emulator would draw past the pane if the
/// remainder were kept.
#[test]
fn a_partial_cell_is_dropped() {
    let metrics = CellMetrics {
        advance: px(8.0),
        line_height: px(16.0),
    };
    let grid = grid_for(
        &metrics,
        gpui::Bounds {
            origin: gpui::Point::default(),
            size: size(px(805.0), px(407.0)),
        },
    );
    assert_eq!((grid.cols, grid.rows), (100, 25));
}

/// The pixel cell the PTY is told is whole pixels, so the child's own idea
/// of the pane matches the one it is painted into.
#[test]
fn the_cell_size_is_whole_pixels() {
    let metrics = CellMetrics {
        advance: px(8.4),
        line_height: px(15.6),
    };
    let grid = grid_for(&metrics, gpui::Bounds::default());
    assert_eq!((grid.cell_width, grid.cell_height), (8, 16));
}

/// The drop area appears for a floating drag only while Shift is held, and
/// for a tab being rearranged regardless.
///
/// The area is painted by the dock, so the rule is stated here on the two
/// facts a renderer is handed — the drag session and the modifiers — rather
/// than on the indicator the dock builds.
#[test]
fn the_drop_area_is_gated_on_shift_for_a_host_drag() {
    assert!(!drop_indicator_visible(HOST_DRAG_SESSION, false));
    assert!(drop_indicator_visible(HOST_DRAG_SESSION, true));
    // A tab's own drag is numbered from 1, and its area is never gated: the
    // gesture never asked for a modifier.
    assert!(drop_indicator_visible(1, false));
    assert!(drop_indicator_visible(7, false));
}

/// The actions a title-bar button can carry, as the label a probe records.
const CLOSE: &str = "close";
const FLOAT: &str = "float";

/// A view that stands in for the workspace: it draws one pane's title
/// buttons and records which action arrived, and for which pane.
///
/// `label` is the id the buttons carry; it is the probe's own entity id, so
/// a correct dispatch comes back with exactly that.
struct Probe {
    seen: std::rc::Rc<std::cell::Cell<Option<(&'static str, EntityId)>>>,
    focus: FocusHandle,
    docked: bool,
    label: EntityId,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = cx;
        let suffix: gpui::AnyElement = if self.docked {
            docked_title_suffix(self.label, &Theme::default()).into_any_element()
        } else {
            floating_title_suffix(self.label, &Theme::default()).into_any_element()
        };
        let seen_close = self.seen.clone();
        let seen_float = self.seen.clone();
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_action(
                cx.listener(move |_probe, action: &ClosePanel, _window, _cx| {
                    seen_close.set(Some((CLOSE, action.0)));
                }),
            )
            .on_action(
                cx.listener(move |_probe, action: &FloatPanel, _window, _cx| {
                    seen_float.set(Some((FLOAT, action.0)));
                }),
            )
            .child(suffix)
    }
}

/// Click the named button on a docked or floating title bar, and assert the
/// action that reaches the workspace.
///
/// The buttons dispatch through the *window*, not the context: `cx` reaches
/// the active window with `WindowHandle::update`, which is refused while the
/// click that would make the call is still being dispatched — the failure
/// logs a bare `window not found` and nothing happens. A simulated click on
/// the real button is what covers that, and the assertion on the id covers
/// the action arriving for the right pane.
fn clicking_a_title_button_dispatches(
    cx: &mut TestAppContext,
    selector: &'static str,
    docked: bool,
    expected: &'static str,
) {
    let seen = std::rc::Rc::new(std::cell::Cell::new(None));
    // The `+` button is gpui-component chrome and reads that crate's
    // globals while it lays itself out, so a test app has to install them
    // the way the app does at startup or the draw panics.
    init_kit(cx);
    let (view, cx) = cx.add_window_view({
        let seen = seen.clone();
        move |window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let label = cx.entity_id();
            Probe {
                seen,
                focus,
                docked,
                label,
            }
        }
    });
    cx.run_until_parked();

    let button = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("the pane drew its {selector} button"));
    cx.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(button.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    assert_eq!(
        seen.get(),
        Some((expected, view.entity_id())),
        "{selector} must ask the workspace to {expected} the pane it was drawn on"
    );
}

/// A docked pane's ⇱ asks to float it.
#[gpui::test]
fn clicking_float_asks_to_float_the_pane(cx: &mut TestAppContext) {
    clicking_a_title_button_dispatches(cx, "title-button-⇱", true, FLOAT);
}

/// A docked pane's × asks to close it.
#[gpui::test]
fn clicking_close_asks_to_close_the_pane(cx: &mut TestAppContext) {
    clicking_a_title_button_dispatches(cx, "title-button-×", true, CLOSE);
}

/// A floating pane has no dock button: it goes back by being dragged, so
/// its title bar carries only the ×.
#[gpui::test]
fn a_floating_pane_offers_only_close(cx: &mut TestAppContext) {
    init_kit(cx);
    let (_view, cx) = cx.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let label = cx.entity_id();
        Probe {
            seen: std::rc::Rc::new(std::cell::Cell::new(None)),
            focus,
            docked: false,
            label,
        }
    });
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("title-button-×").is_some(),
        "a floating pane can still be closed"
    );
    assert!(
        cx.debug_bounds("title-button-⇲").is_none(),
        "and has no button to dock it back — that is the drag's job"
    );
}

// ---- opening a tab must not switch a group the user did not touch ----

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

/// A window root that just shows a dock — the smallest `Render` view that
/// can host one, so a test can drive the real `DockArea` in a real window.
struct DockHost {
    dock: Entity<DockArea>,
}

impl Render for DockHost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.dock.clone()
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

/// How many tabs each group holds, in tree order.
///
/// The measure a drop is judged by: a merge grows one group's count, and a
/// split adds a group. Counting is insensitive to the pane kinds the tests
/// use, unlike naming a group's panel.
fn group_sizes(dock: &DockArea) -> Vec<usize> {
    let Some(tree) = dock.layout(DockPlacement::Center) else {
        return Vec::new();
    };
    let mut counts = Vec::new();
    tree.root().walk(&mut |node| {
        if let PaneRef::Tabs { panels, .. } = node.kind() {
            counts.push(panels.len());
        }
    });
    counts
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
        let dock = dock_area("tab-test", &DropZones::default(), window, cx);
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
        let dock = dock_area("drop-test", &DropZones::default(), window, cx);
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
        let dock = dock_area("drop-test", &DropZones::default(), window, cx);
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
        let dock = dock_area("edge-drop-test", &DropZones::default(), window, cx);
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

// ---- a floating pane is closed by dropping it from the floating list ----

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
            pick: None,
            clipboard: None,
            groups: Default::default(),
            dragging: None,
            leaving: None,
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
            pick: None,
            clipboard: None,
            groups: Default::default(),
            dragging: None,
            leaving: None,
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
fn floating_over_dock(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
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
            pick: None,
            clipboard: None,
            groups: Default::default(),
            dragging: None,
            leaving: None,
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

/// Press on `from`, drag across to `to`, release there, all with the same
/// modifiers.
///
/// The moves are stepped because the drag starts on the second one: the
/// first only records that the pointer left the press. The modifiers ride
/// on every event, including the release — that is the one the drop reads.
fn drag_and_release(
    cx: &mut VisualTestContext,
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    modifiers: Modifiers,
) {
    cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
    cx.run_until_parked();
    for step in 1..=6 {
        let t = step as f32 / 6.0;
        let at = gpui::Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        cx.simulate_mouse_move(at, Some(MouseButton::Left), modifiers);
        cx.run_until_parked();
    }
    cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
    cx.run_until_parked();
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
            pick: None,
            clipboard: None,
            groups: Default::default(),
            dragging: None,
            leaving: None,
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

// ---- selecting a terminal's text and copying it ----

/// A terminal panel in its own window, showing `text`.
///
/// The child is `cat`, which waits quietly; the text is fed straight into
/// the emulator, since the read loop that would carry real output is not
/// started under the test scheduler.
fn terminal_showing<'a>(
    cx: &'a mut TestAppContext,
    text: &'static [u8],
) -> (Entity<TerminalPanel>, &'a mut VisualTestContext) {
    init_kit(cx);
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let start = crate::shells::Start {
            args: vec!["-c".into(), "cat".into()],
            env: Vec::new(),
        };
        TerminalPanel::new("/bin/sh", &start, None, window, cx).expect("spawn cat")
    });
    cx.update(|_window, cx| {
        panel.update(cx, |panel, cx| {
            panel.pane.update(cx, |terminal, _| terminal.feed(text));
            cx.notify();
        });
    });
    cx.run_until_parked();
    (panel, cx)
}

/// The window point a fraction of the way into a cell of the first row.
fn cell_point(
    panel: &Entity<TerminalPanel>,
    col: f32,
    cx: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    cx.update(|_window, cx| {
        let panel = panel.read(cx);
        let area = panel.area.get().expect("the grid was laid out");
        gpui::Point::new(
            area.origin.x + panel.metrics.advance * col,
            area.origin.y + panel.metrics.line_height * 0.5,
        )
    })
}

/// The whole gesture through the real pointer: a drag across a word, then
/// Ctrl+Shift+C's action, puts exactly that word on the clipboard.
///
/// This is what covers the seam the emulator's own tests cannot: turning a
/// window position into the right cell, the handlers being on the panel,
/// and the copy action reaching the focused terminal.
#[gpui::test]
fn dragging_over_a_terminal_and_copying_puts_the_text_on_the_clipboard(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"hello world");
    let from = cell_point(&panel, 6.1, cx);
    let to = cell_point(&panel, 10.9, cx);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.dispatch_action(Copy);
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("world".to_string()),
    );
}

/// A drag that leaves the pane goes on selecting from its edge: dragged
/// past the window's right side, the selection reaches the end of the row.
#[gpui::test]
fn a_drag_past_the_pane_selects_to_its_edge(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"hello world");
    let from = cell_point(&panel, 6.1, cx);
    let past = gpui::Point::new(from.x + px(10_000.0), from.y);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(past, Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(selected_text(&panel, cx).as_deref(), Some("world"));

    cx.simulate_mouse_up(past, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(selected_text(&panel, cx).as_deref(), Some("world"));
}

/// Held above the pane, a selection scrolls back into the history and
/// takes in the lines it brings into view.
#[gpui::test]
fn a_selection_held_above_the_pane_scrolls_back(cx: &mut TestAppContext) {
    let text: &'static [u8] = Box::leak(
        (1..=200)
            .map(|n| format!("line {n}\r\n"))
            .collect::<String>()
            .into_bytes()
            .into_boxed_slice(),
    );
    let (panel, cx) = terminal_showing(cx, text);
    let top = visible_rows(&panel, cx)[0].trim().to_string();
    let first: u32 = top["line ".len()..].parse().expect("a line number");

    let from = cell_point(&panel, 3.0, cx);
    let above = gpui::Point::new(
        from.x,
        from.y - cx.update(|_w, cx| panel.read(cx).metrics.line_height) * 3.0,
    );
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(above, Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    cx.simulate_mouse_up(above, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    let selected = selected_text(&panel, cx).expect("a selection");
    let earlier = format!("line {}\n", first - 10);
    assert!(
        selected.contains(&earlier),
        "the view scrolled back past {earlier:?}; selected {selected:?}"
    );
    let before_top = format!("line {}\n", first - 1);
    assert!(
        selected.ends_with(&format!("{before_top}lin")),
        "it runs down to where the press was, three cells into {top:?}; selected {selected:?}"
    );

    // Let go, the scrolling stops.
    let now = visible_rows(&panel, cx)[0].clone();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(visible_rows(&panel, cx)[0], now);
}

/// The rows on screen, as text.
fn visible_rows(panel: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_window, cx| {
        let screen = panel.read(cx).pane.read(cx).screen();
        let screen = screen.lock().expect("screen lock");
        (0..screen.rows)
            .map(|row| {
                screen
                    .row(row)
                    .iter()
                    .map(|cell| cell.text_or_space())
                    .collect::<String>()
            })
            .collect()
    })
}

/// With nothing selected, a copy leaves the clipboard as it was rather than
/// emptying it.
#[gpui::test]
fn copying_with_nothing_selected_keeps_the_clipboard(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"hello world");
    cx.update(|_window, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("kept".into()));
    });

    // A plain click: focuses the terminal, selects nothing.
    let at = cell_point(&panel, 2.5, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.dispatch_action(Copy);
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("kept".to_string()),
    );
}

// ---- reporting the mouse to a child that asked for it ----

/// Normal mouse tracking with SGR reports, the way vim or htop asks.
const TRACK_MOUSE: &[u8] = b"\x1b[?1000h\x1b[?1006h";

/// Wait for `needle` on the panel's screen, pumping the child's output by
/// hand: the read loop is not running under the test scheduler.
///
/// The child is `cat` in a canonical-mode tty, so whatever reached it is
/// echoed back — an escape shows as `^[` — which is the evidence that a
/// report was really written to the child.
fn wait_for_screen(
    panel: &Entity<TerminalPanel>,
    needle: &str,
    cx: &mut VisualTestContext,
) -> Result<String, String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let text = cx.update(|_window, cx| {
            panel.update(cx, |panel, cx| {
                panel.pane.update(cx, |terminal, _| {
                    terminal.pump();
                    let screen = terminal.screen();
                    let screen = screen.lock().expect("screen lock");
                    (0..screen.rows)
                        .map(|row| {
                            screen
                                .row(row)
                                .iter()
                                .map(|cell| cell.text_or_space())
                                .collect::<String>()
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            })
        });
        if text.contains(needle) {
            return Ok(text);
        }
        if std::time::Instant::now() >= deadline {
            return Err(text);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn selected_text(panel: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_window, cx| panel.read(cx).pane.read(cx).selected_text())
}

/// With the child tracking the mouse, a click goes to it as a press and a
/// release, and selects nothing.
#[gpui::test]
fn a_click_is_reported_to_a_child_that_tracks_the_mouse(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, TRACK_MOUSE);
    let at = cell_point(&panel, 2.5, cx);

    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    // Column 3, row 1, as 1-based cells; `M` is the press, `m` the release.
    let screen = wait_for_screen(&panel, "^[[<0;3;1M^[[<0;3;1m", cx)
        .unwrap_or_else(|screen| panic!("the click never reached the child:\n{screen}"));
    assert!(!screen.is_empty());
    assert_eq!(
        selected_text(&panel, cx),
        None,
        "a reported click selects nothing"
    );
}

/// The wheel goes to a tracking child as button 4/5 presses, instead of
/// scrolling the scrollback.
#[gpui::test]
fn the_wheel_is_reported_to_a_child_that_tracks_the_mouse(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, TRACK_MOUSE);
    let at = cell_point(&panel, 0.5, cx);

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0.0, 1.0)),
        ..Default::default()
    });
    cx.run_until_parked();

    wait_for_screen(&panel, "^[[<64;1;1M", cx)
        .unwrap_or_else(|screen| panic!("the wheel never reached the child:\n{screen}"));
}

/// Shift keeps the mouse for the terminal: a Shift-drag selects text even
/// while the child tracks the mouse, and nothing is reported.
#[gpui::test]
fn shift_selects_in_spite_of_a_tracking_child(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"\x1b[?1000h\x1b[?1006hhello world");
    let from = cell_point(&panel, 6.1, cx);
    let to = cell_point(&panel, 10.9, cx);

    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::shift());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::shift());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::shift());
    cx.run_until_parked();

    assert_eq!(selected_text(&panel, cx).as_deref(), Some("world"));
    assert!(
        wait_for_screen(&panel, "^[[<", cx).is_err(),
        "a Shift gesture is not reported to the child"
    );
}

// ---- the terminal's context menu ----

fn terminal_has_focus(panel: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| panel.read(cx).focus.is_focused(window))
}

/// A right click opens the menu, and its items act on this terminal.
///
/// The menu's items have no selector to click, so it is driven the way a
/// keyboard user would: it takes the focus when it opens, Up wraps to its
/// last item (Attach To…), and four more Ups reach Select All (Split, off
/// for a terminal no workspace made, is passed over), and
/// Enter runs it — which can only select the
/// terminal's text if the menu dispatched to the terminal it was opened on.
#[gpui::test]
fn a_right_click_opens_a_menu_that_acts_on_the_terminal(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"hello world");
    let at = cell_point(&panel, 2.5, cx);

    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();
    assert!(
        !terminal_has_focus(&panel, cx),
        "the menu opened and took the keyboard"
    );

    cx.simulate_keystrokes("up up up up up enter");
    cx.run_until_parked();

    assert_eq!(selected_text(&panel, cx).as_deref(), Some("hello world"));
    assert!(
        terminal_has_focus(&panel, cx),
        "the keyboard goes back to the terminal once the menu is done"
    );
}

/// While the child tracks the mouse the right button is its, so a right
/// click is reported and no menu opens.
#[gpui::test]
fn a_right_click_goes_to_a_child_that_tracks_the_mouse(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, TRACK_MOUSE);
    let at = cell_point(&panel, 2.5, cx);

    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    cx.run_until_parked();

    // Button 2 is the right one.
    wait_for_screen(&panel, "^[[<2;3;1M^[[<2;3;1m", cx)
        .unwrap_or_else(|screen| panic!("the right click never reached the child:\n{screen}"));
    assert!(terminal_has_focus(&panel, cx), "and no menu took the focus");
}

/// Select All's binding selects the whole terminal, and the selection is
/// what a copy then takes.
#[gpui::test]
fn select_all_then_copy_copies_everything(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"first\r\nsecond");
    // Focus the terminal, as a click on it does.
    let at = cell_point(&panel, 0.5, cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.dispatch_action(SelectAll);
    cx.dispatch_action(Copy);
    cx.run_until_parked();

    assert_eq!(
        cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("first\nsecond".to_string()),
    );
}

mod keymap {
    //! The keymap's contexts, through real keystrokes: a binding fires in
    //! the pane whose context it names, and nowhere else.

    use super::*;
    use termfiles_files::{Entry, Kind};

    fn entry(name: &str) -> Entry {
        Entry {
            name: name.to_string(),
            path: PathBuf::from("/").join(name),
            kind: Kind::File,
            len: 0,
            ok: true,
        }
    }

    /// A file pane, focused, listing `names` under `/`.
    fn files_showing<'a>(
        cx: &'a mut TestAppContext,
        names: &[&str],
    ) -> (Entity<FilesPanel>, &'a mut VisualTestContext) {
        init_kit(cx);
        let entries: Vec<Entry> = names.iter().map(|name| entry(name)).collect();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let panel = FilesPanel::new(PathBuf::from("/"), cx);
            panel.pane.update(cx, |files, _| {
                files.set_listing(&PathBuf::from("/"), Ok(entries))
            });
            panel.focus.focus(window, cx);
            panel
        });
        cx.run_until_parked();
        (panel, cx)
    }

    fn selected_name(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_window, cx| {
            panel
                .read(cx)
                .pane
                .read(cx)
                .cursor_entry()
                .map(|entry| entry.name.clone())
        })
    }

    /// The file pane's keys are bindings now, in its own context.
    #[gpui::test]
    fn the_arrow_keys_move_the_file_selection(cx: &mut TestAppContext) {
        let (panel, cx) = files_showing(cx, &["a", "b", "c"]);
        assert_eq!(selected_name(&panel, cx).as_deref(), Some("a"));

        cx.simulate_keystrokes("down down");
        assert_eq!(selected_name(&panel, cx).as_deref(), Some("c"));
        cx.simulate_keystrokes("up");
        assert_eq!(selected_name(&panel, cx).as_deref(), Some("b"));
    }

    /// The names the pane shows, in the order shown, and whether its search
    /// bar is open.
    fn shown(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> (Vec<String>, bool) {
        cx.update(|_window, cx| {
            let panel = panel.read(cx);
            let pane = panel.pane.read(cx);
            let names = pane
                .rows()
                .iter()
                .map(|row| pane.entries()[row.entry].name.clone())
                .collect();
            (names, panel.searching())
        })
    }

    /// A fresh directory for one test, gone again when it ends.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A file pane on a fresh directory holding `names` (a name ending in
    /// `/` a directory), focused.
    fn files_in<'a>(
        cx: &'a mut TestAppContext,
        test: &str,
        names: &[&str],
    ) -> (Entity<FilesPanel>, Scratch, &'a mut VisualTestContext) {
        init_kit(cx);
        let dir =
            std::env::temp_dir().join(format!("termfiles-search-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in names {
            match name.strip_suffix('/') {
                Some(sub) => std::fs::create_dir_all(dir.join(sub)).unwrap(),
                None => std::fs::write(dir.join(name), "").unwrap(),
            }
        }
        let start = dir.clone();
        let (panel, cx) = cx.add_window_view(move |window, cx| {
            let mut panel = FilesPanel::new(start, cx);
            panel.reload(cx);
            panel.focus.focus(window, cx);
            panel
        });
        cx.run_until_parked();
        (panel, Scratch(dir), cx)
    }

    fn cwd(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> PathBuf {
        cx.update(|_, cx| panel.read(cx).cwd(cx))
    }

    fn listing_has_keys(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| panel.read(cx).focus.is_focused(window))
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    /// A character typed on the listing opens the search bar with it; the
    /// field then takes the rest and edits it, the arrows still move the
    /// cursor, emptying it leaves it open (Backspace on nothing going
    /// nowhere), and Escape closes it, giving the listing the keyboard back.
    #[gpui::test]
    fn typing_on_the_listing_opens_the_search_bar(cx: &mut TestAppContext) {
        let (panel, dir, cx) = files_in(cx, "typed", &["alpha", "beta", "bravo", "lab"]);

        cx.simulate_keystrokes("b");
        assert_eq!(shown(&panel, cx), (names(&["beta", "bravo", "lab"]), true));
        cx.simulate_keystrokes("r");
        assert_eq!(shown(&panel, cx), (names(&["bravo"]), true));
        cx.simulate_keystrokes("backspace down");
        assert_eq!(selected_name(&panel, cx).as_deref(), Some("bravo"));

        cx.simulate_keystrokes("backspace backspace");
        let all = names(&["alpha", "beta", "bravo", "lab"]);
        assert_eq!(
            shown(&panel, cx),
            (all.clone(), true),
            "emptied, still open"
        );
        assert_eq!(cwd(&panel, cx), dir.0, "Backspace on nothing went nowhere");

        cx.simulate_keystrokes("escape");
        assert_eq!(shown(&panel, cx), (all, false));
        assert!(listing_has_keys(&panel, cx));
        cx.simulate_keystrokes("down");
        assert_eq!(selected_name(&panel, cx).as_deref(), Some("lab"));
    }

    /// Enter in the field opens the row under the cursor; going into a
    /// directory closes the bar, and the listing has the keyboard.
    #[gpui::test]
    fn enter_in_the_search_bar_goes_into_the_directory(cx: &mut TestAppContext) {
        let (panel, dir, cx) = files_in(cx, "enter", &["inner/", "notes"]);
        std::fs::write(dir.0.join("inner/file"), "").unwrap();

        cx.simulate_keystrokes("i n enter");
        cx.run_until_parked();
        assert_eq!(cwd(&panel, cx), dir.0.join("inner"));
        assert_eq!(shown(&panel, cx), (names(&["file"]), false));
        assert!(listing_has_keys(&panel, cx));
    }

    /// With `[files] vim-keys`, the listing moves by vim's keys and a
    /// character no longer opens the search bar; `/` does, and in it the same
    /// characters are text.
    #[gpui::test]
    fn vim_keys_move_about_the_listing_and_slash_searches(cx: &mut TestAppContext) {
        let mut settings = crate::settings::Settings::default();
        settings.files.vim_keys = true;
        cx.update(|cx| cx.set_global(settings));
        let (panel, dir, cx) = files_in(cx, "vim", &["inner/", "alpha", "beta", "gamma"]);
        let cursor = |cx: &mut VisualTestContext| selected_name(&panel, cx);

        cx.simulate_keystrokes("j j");
        assert_eq!(cursor(cx).as_deref(), Some("beta"));
        assert!(
            !shown(&panel, cx).1,
            "a character is a command, not a search"
        );
        cx.simulate_keystrokes("k");
        assert_eq!(cursor(cx).as_deref(), Some("alpha"));
        cx.simulate_keystrokes("shift-g");
        assert_eq!(cursor(cx).as_deref(), Some("gamma"));
        cx.simulate_keystrokes("g g");
        assert_eq!(cursor(cx).as_deref(), Some("inner"));

        // Space takes the cursor's row out of the selection, or puts it in,
        // and steps down.
        cx.simulate_keystrokes("space space");
        let selected = cx.update(|_, cx| {
            let pane = panel.read(cx).pane.read(cx);
            pane.selected_entries()
                .iter()
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(selected, ["alpha"]);
        assert_eq!(cursor(cx).as_deref(), Some("beta"));

        cx.simulate_keystrokes("/ a l");
        assert!(shown(&panel, cx).1);
        let typed = cx.update(|_, cx| panel.read(cx).pane.read(cx).filter().to_string());
        assert_eq!(typed, "al", "in the field, characters are text");
        // Enter leaves the field for the listing, the rows still narrowed,
        // and the listing's keys work on them.
        cx.simulate_keystrokes("backspace enter");
        assert_eq!(
            shown(&panel, cx),
            (names(&["alpha", "beta", "gamma"]), true)
        );
        assert!(listing_has_keys(&panel, cx));
        assert_eq!(cwd(&panel, cx), dir.0, "nothing was opened");
        cx.simulate_keystrokes("j");
        assert_eq!(cursor(cx).as_deref(), Some("beta"));
        // On the listing, Escape closes the bar.
        cx.simulate_keystrokes("escape");
        assert!(!shown(&panel, cx).1);
        cx.simulate_keystrokes("f f");
        assert!(shown(&panel, cx).1, "f opens it too");
        let typed = cx.update(|_, cx| panel.read(cx).pane.read(cx).filter().to_string());
        assert_eq!(typed, "f", "and the next f is text");
        cx.simulate_keystrokes("escape");
        assert!(!shown(&panel, cx).1);

        // On a file, `l` does nothing: opening is `o` and Enter. Were it
        // opened, the opener would leave a mark.
        let mark = dir.0.join("opened");
        let script = dir.0.join("opener.sh");
        std::fs::write(&script, format!("touch '{}'\n", mark.display())).unwrap();
        cx.update(|_, cx| {
            let mut settings = crate::settings::Settings::get(cx).clone();
            settings.files.opener = format!("sh {}", script.display());
            cx.set_global(settings);
        });
        cx.simulate_keystrokes("g g j l");
        cx.run_until_parked();
        assert_eq!(cursor(cx).as_deref(), Some("alpha"));
        assert_eq!(cwd(&panel, cx), dir.0);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!mark.exists(), "l opened a file");

        cx.simulate_keystrokes("g g l");
        cx.run_until_parked();
        assert_eq!(cwd(&panel, cx), dir.0.join("inner"));
        cx.simulate_keystrokes("h");
        cx.run_until_parked();
        assert_eq!(cwd(&panel, cx), dir.0);
    }

    /// Back up in the parent, the cursor is on the directory just left.
    #[gpui::test]
    fn going_up_puts_the_cursor_on_the_directory_left(cx: &mut TestAppContext) {
        let (panel, dir, cx) = files_in(cx, "up", &["apple/", "inner/", "zebra/", "notes"]);
        std::fs::create_dir_all(dir.0.join("inner/before")).unwrap();
        std::fs::create_dir_all(dir.0.join("inner/deep")).unwrap();
        let step = |keys: &str, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
        };
        // Down two: inner, then deep (the second row there).
        step("down enter", cx);
        step("down enter", cx);
        assert_eq!(cwd(&panel, cx), dir.0.join("inner/deep"));
        step("backspace", cx);
        assert_eq!(selected_name(&panel, cx).as_deref(), Some("deep"));
        step("backspace", cx);
        assert_eq!(cwd(&panel, cx), dir.0);
        assert_eq!(selected_name(&panel, cx).as_deref(), Some("inner"));
        // Back down the way it came.
        step("enter", cx);
        assert_eq!(selected_name(&panel, cx).as_deref(), Some("deep"));
    }

    /// Ctrl+F opens the bar empty; Escape on the listing closes an open one
    /// before it does anything to the selection.
    #[gpui::test]
    fn ctrl_f_opens_the_search_bar_and_escape_closes_it(cx: &mut TestAppContext) {
        let (panel, _dir, cx) = files_in(cx, "ctrlf", &["one", "two"]);
        cx.simulate_keystrokes("ctrl-f");
        assert_eq!(shown(&panel, cx), (names(&["one", "two"]), true));
        cx.simulate_keystrokes("t w");
        assert_eq!(shown(&panel, cx), (names(&["two"]), true));

        cx.update(|window, cx| panel.update(cx, |panel, cx| panel.focus.focus(window, cx)));
        cx.simulate_keystrokes("escape");
        assert_eq!(shown(&panel, cx), (names(&["one", "two"]), false));
    }

    /// Ctrl+Shift+C is bound in the terminal's context, and copies there.
    #[gpui::test]
    fn the_copy_chord_copies_in_a_terminal(cx: &mut TestAppContext) {
        let (panel, cx) = terminal_showing(cx, b"hello world");
        let from = cell_point(&panel, 6.1, cx);
        let to = cell_point(&panel, 10.9, cx);
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        cx.simulate_keystrokes("ctrl-shift-c");
        assert_eq!(
            cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
            Some("world".to_string()),
        );
    }

    /// A key the file pane binds still reaches the program in a terminal:
    /// the binding lives in the `Files` context, which a terminal is not in.
    /// Home in a terminal is the program's own key, `ESC [ H`.
    #[gpui::test]
    fn a_file_pane_binding_does_not_take_a_terminal_key(cx: &mut TestAppContext) {
        let (panel, cx) = terminal_showing(cx, b"");
        let at = cell_point(&panel, 0.5, cx);
        // Focus the terminal, as a click on it does.
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        wait_for_screen(&panel, "^[[H", cx)
            .unwrap_or_else(|screen| panic!("Home never reached the program:\n{screen}"));
    }
}

mod settings {
    //! The settings reach the panes they describe.

    use super::*;
    use crate::keymap::Binding;
    use crate::settings::{Settings, TerminalSettings};
    use std::borrow::Cow;

    /// Install `settings` the way startup does, before anything reads
    /// them: the keymap is built from them too.
    fn install(cx: &mut TestAppContext, settings: Settings) {
        cx.update(|cx| cx.set_global(settings));
    }

    #[gpui::test]
    fn a_terminal_starts_with_the_theme_and_the_font(cx: &mut TestAppContext) {
        install(
            cx,
            Settings {
                terminal: TerminalSettings {
                    font_family: "Configured Mono".into(),
                    ..TerminalSettings::default()
                },
                theme: Theme {
                    background: 0x112233,
                    foreground: 0x445566,
                    ..Theme::default()
                },
                ..Settings::default()
            },
        );
        let (panel, cx) = terminal_showing(cx, b"");
        let (background, foreground, font) = cx.update(|_window, cx| {
            let panel = panel.read(cx);
            let screen = panel.pane.read(cx).screen();
            let screen = screen.lock().expect("screen lock");
            (
                screen.background.to_hex(),
                screen.foreground.to_hex(),
                panel.style.font_family.to_string(),
            )
        });
        assert_eq!((background, foreground), (0x112233, 0x445566));
        assert_eq!(font, "Configured Mono");
    }

    #[gpui::test]
    fn the_configured_shell_wins_over_shell(cx: &mut TestAppContext) {
        install(
            cx,
            Settings {
                terminal: TerminalSettings {
                    shell: Some("/configured/shell".into()),
                    ..TerminalSettings::default()
                },
                ..Settings::default()
            },
        );
        assert_eq!(
            cx.update(|cx| super::super::terminal::default_shell(cx)),
            "/configured/shell"
        );
    }

    /// A `[[keymap]]` row is bound like a built-in one.
    #[gpui::test]
    fn a_user_keymap_row_is_bound(cx: &mut TestAppContext) {
        install(
            cx,
            Settings {
                keymap: vec![Binding {
                    keys: Cow::Borrowed("ctrl-shift-x"),
                    action: Cow::Borrowed("terminal::SelectAll"),
                    context: Cow::Borrowed("Terminal"),
                    args: None,
                    steps: Vec::new(),
                }],
                ..Settings::default()
            },
        );
        let (panel, cx) = terminal_showing(cx, b"hello");
        let at = cell_point(&panel, 0.5, cx);
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();

        cx.simulate_keystrokes("ctrl-shift-x");
        assert_eq!(selected_text(&panel, cx).as_deref(), Some("hello"));
    }
}

mod layouts {
    //! A workspace built from a layout: the panes it names, where they go,
    //! and how big.

    use super::*;
    use crate::layout::Layout;
    use gpui_kit::component::dock::PaneRef;

    /// A workspace built from `text`, and the viewport it was built in.
    pub(super) fn workspace_from<'a>(
        cx: &'a mut TestAppContext,
        text: &str,
    ) -> (Entity<Workspace>, (f32, f32), &'a mut VisualTestContext) {
        init_kit(cx);
        let layout = Layout::parse(text).unwrap_or_else(|err| panic!("{err}"));
        let viewport = std::rc::Rc::new(std::cell::Cell::new((0.0, 0.0)));
        let (workspace, cx) = cx.add_window_view({
            let viewport = viewport.clone();
            move |window, cx| {
                let size = window.viewport_size();
                viewport.set((f32::from(size.width), f32::from(size.height)));
                Workspace::new(&layout.root, window, cx)
            }
        });
        cx.run_until_parked();
        (workspace, viewport.get(), cx)
    }

    /// Every split's child sizes in the tree, in pre-order.
    fn split_sizes(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<Vec<Option<f32>>> {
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
    /// them: by then the nesting they were relative to is gone.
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

    /// With a terminal in the layout, the keyboard starts on it.
    #[gpui::test]
    fn the_keyboard_starts_on_the_first_terminal(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(
            cx,
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              { tabs = [{ files = { dir = "/" } }] },
              { tabs = [{ terminal = { dir = "/", shell = "/bin/cat" } }] },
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

    /// The first panel of each tab group, left to right.
    pub(super) fn group_panels(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<EntityId> {
        cx.update(|_window, cx| {
            let dock = workspace.read(cx).dock.read(cx);
            tab_groups(dock)
                .into_iter()
                .filter_map(|group| active_panel_of(dock, group))
                .filter_map(|panel| Some(dock.panel(panel)?.view().entity_id()))
                .collect()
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
                workspace.before_drop = Some(Shares::measure(workspace.dock.read(cx), cx));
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
        //! A tab dragged by the real pointer onto a group in a stack: near
        //! the group's outer edge it lands beside the whole stack, further
        //! in beside the group alone.

        use super::*;
        use gpui::{Axis, Bounds, Pixels, Point};
        use gpui_kit::component::dock::PaneNode;

        /// A file pane left of a stack of two.
        const STACK: &str = r#"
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
                    .map(|node| workspace.drop_zones.bounds(node).expect("drawn"))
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
            let close = cx.debug_bounds("title-button-×").expect("a tab drawn");
            let own = groups
                .iter()
                .find(|bounds| bounds.contains(&close.center()))
                .expect("the × is in a group");
            group.origin + Point::new(px(24.0), close.center().y - own.top())
        }

        /// Drag group `from`'s tab to `to` within the stack's top group.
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
        fn at_the_outer_edge_a_pane_lands_beside_the_stack(cx: &mut TestAppContext) {
            let (workspace, _, cx) = workspace_from(cx, STACK);
            let names = names(&workspace, cx);
            assert_eq!(shape(&workspace, &names, cx), "H(a, V(b, c))");

            drag_to(
                &workspace,
                |top| Point::new(top.right() - px(4.0), top.center().y),
                cx,
            );
            assert_eq!(shape(&workspace, &names, cx), "H(V(b, c), a)");
            assert_eq!(
                cx.update(|_window, cx| workspace.read(cx).wide_drop),
                None,
                "nothing left shown"
            );
        }

        #[gpui::test]
        fn further_in_a_pane_lands_beside_the_group(cx: &mut TestAppContext) {
            let (workspace, _, cx) = workspace_from(cx, STACK);
            let names = names(&workspace, cx);
            drag_to(
                &workspace,
                |top| Point::new(top.right() - top.size.width * 0.25, top.center().y),
                cx,
            );
            assert_eq!(shape(&workspace, &names, cx), "H(V(H(b, a), c))");
        }

        /// A floating pane docked with Shift lands beside the stack too.
        #[gpui::test]
        fn a_floating_pane_docks_beside_the_stack(cx: &mut TestAppContext) {
            let (workspace, _, cx) = workspace_from(cx, STACK);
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
            let (workspace, _, cx) = workspace_from(cx, STACK);
            let groups = group_bounds(&workspace, cx);
            let grab = first_tab(groups[0], &groups, cx);
            let top = groups[1];
            let stack = top.union(&groups[2]);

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
                    workspace.wide_drop.map(|(wide, _)| wide.zone),
                    workspace.drop_zones.wide_shown(),
                )
            });
            let half = Bounds::new(
                Point::new(stack.center().x, stack.top()),
                gpui::size(stack.size.width / 2.0, stack.size.height),
            );
            assert_eq!(shown, (Some(half), true), "the right half of the stack");

            move_to(top.center(), cx);
            let shown = cx.update(|_window, cx| {
                let workspace = workspace.read(cx);
                (
                    workspace.wide_drop.is_some(),
                    workspace.drop_zones.wide_shown(),
                )
            });
            assert_eq!(shown, (false, false));
            cx.simulate_mouse_up(top.center(), MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
        }
    }
}

mod palette {
    //! The command palette, driven by its keys: what it offers where, and
    //! that a command runs on the pane it was asked for from.

    use super::*;
    use crate::layout::{self, Layout};
    use gpui_kit::component::dock::PaneRef;
    use std::path::Path;

    /// A workspace of a file pane beside a terminal showing `text`, and
    /// the two panes.
    ///
    /// The terminal runs `cat`, which prints nothing unless given input: a
    /// shell's prompt would arrive from the pty's reader thread at any
    /// moment, which the test scheduler refuses as nondeterminism.
    pub(super) fn workspace_with_text<'a>(
        cx: &'a mut TestAppContext,
        text: &'static [u8],
    ) -> (
        Entity<Workspace>,
        Entity<FilesPanel>,
        Entity<TerminalPanel>,
        &'a mut VisualTestContext,
    ) {
        init_kit(cx);
        let layout = Layout::parse(
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              { tabs = [{ files = { dir = "/" } }] },
              { tabs = [{ terminal = { dir = "/", shell = "/bin/cat" } }] },
            ]
            "#,
        )
        .unwrap();
        let (workspace, cx) =
            cx.add_window_view(move |window, cx| Workspace::new(&layout.root, window, cx));
        cx.run_until_parked();
        let (files, terminal) = cx.update(|_window, cx| {
            let dock = workspace.read(cx).dock.read(cx);
            let tree = dock.layout(DockPlacement::Center).expect("a center tree");
            let (mut files, mut terminal) = (None, None);
            tree.root().walk(&mut |node| {
                if let PaneRef::Tabs { panels, .. } = node.kind() {
                    for panel in panels {
                        let view = dock.panel(*panel).expect("a docked panel").view();
                        if let Ok(found) = view.clone().downcast::<FilesPanel>() {
                            files = Some(found);
                        } else if let Ok(found) = view.downcast::<TerminalPanel>() {
                            terminal = Some(found);
                        }
                    }
                }
            });
            (files.expect("a file pane"), terminal.expect("a terminal"))
        });
        cx.update(|_window, cx| {
            terminal.update(cx, |terminal, cx| {
                terminal.pane.update(cx, |pane, _| pane.feed(text));
                cx.notify();
            })
        });
        cx.run_until_parked();
        (workspace, files, terminal, cx)
    }

    fn offered(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Vec<String>> {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .palette
                .as_ref()
                .map(|palette| palette.titles(cx))
        })
    }

    /// From a terminal, the palette offers the terminal's commands and
    /// the window's, and not a file pane's.
    #[gpui::test]
    fn the_palette_offers_what_works_where_the_keyboard_is(cx: &mut TestAppContext) {
        let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
        cx.simulate_keystrokes("ctrl-shift-p");
        let titles = offered(&workspace, cx).expect("the palette opened");
        assert!(
            titles.iter().any(|title| title == "Terminal: Copy"),
            "{titles:?}"
        );
        assert!(
            titles
                .iter()
                .any(|title| title == "Workspace: New Terminal"),
            "{titles:?}"
        );
        assert!(
            !titles.iter().any(|title| title.starts_with("Files:")),
            "a file pane's commands mean nothing in a terminal: {titles:?}"
        );
        assert!(
            !titles.iter().any(|title| title.contains("Command Palette")),
            "the palette does not list itself: {titles:?}"
        );
    }

    /// From a file pane, it is the file pane's commands instead.
    #[gpui::test]
    fn from_a_file_pane_it_offers_the_file_panes_commands(cx: &mut TestAppContext) {
        let (workspace, files, _terminal, cx) = workspace_with_text(cx, b"");
        cx.update(|window, cx| files.read(cx).focus.clone().focus(window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-shift-p");
        let titles = offered(&workspace, cx).expect("the palette opened");
        assert!(
            titles.iter().any(|title| title == "Files: Open"),
            "{titles:?}"
        );
        assert!(
            !titles.iter().any(|title| title.starts_with("Terminal:")),
            "{titles:?}"
        );
    }

    /// A command chosen by typing and Enter runs on the terminal the
    /// palette was opened from — not on the palette, which is where the
    /// keyboard was when Enter was pressed.
    #[gpui::test]
    fn a_chosen_command_runs_on_the_pane_it_was_asked_from(cx: &mut TestAppContext) {
        let (workspace, _files, terminal, cx) = workspace_with_text(cx, b"hello");
        cx.simulate_keystrokes("ctrl-shift-p");
        cx.simulate_input("Select All");
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        assert_eq!(
            offered(&workspace, cx),
            None,
            "running a command closes the palette"
        );
        // Everything is selected, the text fed in among it.
        let selected = cx.update(|_window, cx| terminal.read(cx).pane.read(cx).selected_text());
        assert!(
            selected
                .as_deref()
                .is_some_and(|text| text.contains("hello")),
            "Select All ran on the terminal: {selected:?}"
        );
        assert!(
            cx.update(|window, cx| terminal.read(cx).focus.is_focused(window)),
            "and the keyboard is back on the terminal"
        );
    }

    /// Escape closes it and gives the keyboard back.
    #[gpui::test]
    fn escape_closes_the_palette(cx: &mut TestAppContext) {
        let (workspace, _files, terminal, cx) = workspace_with_text(cx, b"");
        cx.simulate_keystrokes("ctrl-shift-p");
        assert!(offered(&workspace, cx).is_some());
        assert!(!cx.update(|window, cx| terminal.read(cx).focus.is_focused(window)));

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(offered(&workspace, cx), None);
        assert!(cx.update(|window, cx| terminal.read(cx).focus.is_focused(window)));
    }

    // ---- saving the layout ----

    fn scratch_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("termfiles-save-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    /// Point the workspace's saving at `dir`, as though it started from
    /// `source`.
    fn save_into(
        workspace: &Entity<Workspace>,
        source: layout::Source,
        dir: &Path,
        cx: &mut VisualTestContext,
    ) {
        let dir = dir.to_owned();
        cx.update(|_window, cx| {
            workspace.update(cx, |workspace, _| {
                workspace.saving.source = Some(source);
                workspace.saving.layouts_dir = Some(dir);
            })
        });
    }

    fn run_command(title: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("ctrl-shift-p");
        cx.simulate_input(title);
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
    }

    fn notice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .notice
                .as_ref()
                .map(|notice| notice.text.to_string())
        })
    }

    /// "Save Layout As" asks for a name in the palette, and saves what is
    /// on screen under it: the split, its share, each pane and where it is.
    #[gpui::test]
    fn save_layout_as_writes_what_is_on_screen(cx: &mut TestAppContext) {
        let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
        let dir = scratch_dir("save-as");
        let source = layout::Source {
            path: None,
            text: "version = 1\napp-id = \"kept\"\n[root]\ntabs = [{ files = {} }]\n".into(),
        };
        save_into(&workspace, source, &dir, cx);

        run_command("Save Layout As", cx);
        assert!(
            offered(&workspace, cx).is_some_and(|rows| rows.is_empty()),
            "the palette now asks for a name, and nothing is typed yet"
        );
        cx.simulate_input("mine");
        cx.run_until_parked();
        assert_eq!(
            offered(&workspace, cx),
            Some(vec!["Save as “mine”".to_string()])
        );
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        assert_eq!(offered(&workspace, cx), None, "saving closes the palette");
        let text = std::fs::read_to_string(dir.join("mine.toml")).expect("the layout was saved");
        let saved = Layout::parse(&text).unwrap();
        assert_eq!(
            saved.app_id, "kept",
            "the rest of the layout it started from is kept"
        );
        let layout::Node::Split { axis, children } = saved.root else {
            panic!("a split, as on screen:\n{text}");
        };
        assert_eq!(axis, layout::Axis::Horizontal);
        assert!(
            matches!(children[0].0, Some(layout::Length::Percent(_))),
            "the first pane's share is saved:\n{text}"
        );
        assert_eq!(children[1].0, None, "the last takes the rest");
        assert_eq!(
            children[0].1,
            layout::Node::Tabs(layout::Group::of(vec![layout::Tab::files("/")]))
        );
        assert_eq!(
            children[1].1,
            layout::Node::Tabs(layout::Group::of(vec![layout::Tab::terminal(
                "/",
                Some("/bin/cat")
            )]))
        );
        assert!(
            notice(&workspace, cx).is_some_and(|text| text.starts_with("Saved")),
            "the save says so"
        );
    }

    /// An existing layout is offered to replace, and the name typed
    /// exactly comes first.
    #[gpui::test]
    fn save_layout_as_offers_the_layouts_there_are(cx: &mut TestAppContext) {
        let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
        let dir = scratch_dir("offers");
        for name in ["terminal", "files", "term"] {
            std::fs::write(dir.join(format!("{name}.toml")), "").unwrap();
        }
        let source = layout::Source {
            path: None,
            text: layout::BUILTIN.into(),
        };
        save_into(&workspace, source, &dir, cx);

        run_command("Save Layout As", cx);
        cx.simulate_input("term");
        cx.run_until_parked();
        assert_eq!(
            offered(&workspace, cx),
            Some(vec![
                "Replace “term”".to_string(),
                "Replace “terminal”".to_string()
            ])
        );
    }

    /// "Save Layout" writes over the file the window started from, and
    /// keeps the rest of that file. (That a terminal is saved where its
    /// shell has `cd`-ed to is the pty's `cwd`, tested in the terminal
    /// crate: the shell here is a silent `cat`, which cannot move.)
    #[gpui::test]
    fn save_layout_writes_over_the_file_it_started_from(cx: &mut TestAppContext) {
        let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
        let dir = scratch_dir("save");
        let path = dir.join("mine.toml");
        let text = "# mine\nversion = 1\n[root]\ntabs = [{ files = {} }]\n";
        std::fs::write(&path, text).unwrap();
        let source = layout::Source {
            path: Some(path.clone()),
            text: text.into(),
        };
        save_into(&workspace, source, &dir, cx);

        run_command("Save Layout", cx);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("# mine\n"),
            "the file's own text is kept:\n{text}"
        );
        let saved = Layout::parse(&text).unwrap();
        let layout::Node::Split { children, .. } = saved.root else {
            panic!("a split:\n{text}");
        };
        assert_eq!(
            children[1].1,
            layout::Node::Tabs(layout::Group::of(vec![layout::Tab::terminal(
                "/",
                Some("/bin/cat")
            )])),
            "the terminal is saved where it is"
        );
    }

    // ---- termfiles msg ----

    fn message(
        workspace: &Entity<Workspace>,
        words: &[&str],
        cx: &mut VisualTestContext,
    ) -> Result<String, String> {
        let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
        let reply = cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_message(&words, window, cx)
            })
        });
        cx.run_until_parked();
        reply
    }

    fn files_count(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
        cx.update(|_window, cx| {
            let dock = workspace.read(cx).dock.read(cx);
            let mut count = 0;
            dock.layout(DockPlacement::Center)
                .expect("a center tree")
                .root()
                .walk(&mut |node| {
                    if let PaneRef::Tabs { panels, .. } = node.kind() {
                        count += panels
                            .iter()
                            .filter(|panel| {
                                dock.panel(**panel).is_some_and(|view| {
                                    view.view().downcast::<FilesPanel>().is_ok()
                                })
                            })
                            .count();
                    }
                });
            count
        })
    }

    /// `action` runs an action as its key would, from where the keyboard is.
    #[gpui::test]
    fn a_message_runs_an_action(cx: &mut TestAppContext) {
        let (workspace, _files, terminal, cx) = workspace_with_text(cx, b"hello");
        assert_eq!(files_count(&workspace, cx), 1);
        assert_eq!(
            message(&workspace, &["action", "workspace::NewFiles"], cx),
            Ok(String::new())
        );
        assert_eq!(files_count(&workspace, cx), 2, "a file pane was opened");

        // Back on the first terminal, a terminal's action acts on it.
        cx.update(|window, cx| terminal.read(cx).focus.clone().focus(window, cx));
        cx.run_until_parked();
        assert_eq!(
            message(&workspace, &["action", "terminal::SelectAll"], cx),
            Ok(String::new())
        );
        assert!(
            cx.update(|_window, cx| terminal.read(cx).pane.read(cx).has_selection()),
            "Select All ran on the terminal with the keyboard"
        );
    }

    #[gpui::test]
    fn a_message_that_cannot_run_is_refused(cx: &mut TestAppContext) {
        let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
        let error = |words: &[&str], cx: &mut VisualTestContext| {
            message(&workspace, words, cx).expect_err("refused")
        };
        assert!(error(&["action", "workspace::Nope"], cx).contains("no action"));
        assert!(
            error(&["action", "files::Open"], cx).contains("nothing where the keyboard is"),
            "a file pane's action, while a terminal has the keyboard"
        );
        assert!(
            error(&["action", "workspace::ClosePanel"], cx).contains("no action"),
            "an action that needs a pane named cannot be sent"
        );
        assert!(error(&["dance"], cx).contains("unknown message"));
    }

    /// `save-layout` saves, and says where.
    #[gpui::test]
    fn a_message_saves_the_layout(cx: &mut TestAppContext) {
        let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
        let dir = scratch_dir("msg-save");
        let source = layout::Source {
            path: None,
            text: layout::BUILTIN.into(),
        };
        save_into(&workspace, source, &dir, cx);
        let reply = message(&workspace, &["save-layout", "from-msg"], cx).unwrap();
        assert!(reply.contains("from-msg.toml"), "{reply}");
        assert!(dir.join("from-msg.toml").is_file());
        assert!(message(&workspace, &["save-layout", "../out"], cx).is_err());
    }
}

mod links {
    //! Panes linked from one's right-click menu or by a layout, terminals and
    //! file panes in any mix: what opens, and how each follows the others.

    use super::super::files::FilesMoved;
    use super::layouts::group_panels;
    use super::*;
    use crate::actions::workspace::{OpenLinkedFiles, OpenLinkedTerminal};
    use crate::layout;
    use crate::settings::{Settings, TerminalSettings};
    use gpui::EntityId;
    use std::cell::Cell;
    use std::path::Path;
    use std::rc::Rc;

    /// The palette's workspace (a file pane at `/`, then a terminal running
    /// a silent `cat`), with `cat` as the configured shell too, so a linked
    /// terminal opened here prints nothing either: a shell's prompt would
    /// arrive from the pty's reader thread, which the test scheduler refuses.
    fn workspace(
        cx: &mut TestAppContext,
    ) -> (
        Entity<Workspace>,
        Entity<FilesPanel>,
        Entity<TerminalPanel>,
        &mut VisualTestContext,
    ) {
        cx.update(|cx| {
            cx.set_global(Settings {
                terminal: TerminalSettings {
                    shell: Some("/bin/cat".into()),
                    ..TerminalSettings::default()
                },
                ..Settings::default()
            })
        });
        super::palette::workspace_with_text(cx, b"")
    }

    fn files_panels(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<Entity<FilesPanel>> {
        cx.update(|_window, cx| {
            let dock = workspace.read(cx).dock.read(cx);
            tab_groups(dock)
                .into_iter()
                .filter_map(|group| active_panel_of(dock, group))
                .filter_map(|panel| dock.panel(panel)?.view().downcast::<FilesPanel>().ok())
                .collect()
        })
    }

    fn terminal_panels(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<Entity<TerminalPanel>> {
        cx.update(|_window, cx| {
            let dock = workspace.read(cx).dock.read(cx);
            tab_groups(dock)
                .into_iter()
                .filter_map(|group| active_panel_of(dock, group))
                .filter_map(|panel| dock.panel(panel)?.view().downcast::<TerminalPanel>().ok())
                .collect()
        })
    }

    fn cwd(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> PathBuf {
        cx.update(|_window, cx| files.read(cx).cwd(cx))
    }

    /// Open a file pane linked with `source`, as its menu item does, and
    /// hand back the new pane.
    fn open_linked_files(
        workspace: &Entity<Workspace>,
        source: EntityId,
        cx: &mut VisualTestContext,
    ) -> Entity<FilesPanel> {
        let before = files_panels(workspace, cx);
        cx.dispatch_action(OpenLinkedFiles(source));
        cx.run_until_parked();
        files_panels(workspace, cx)
            .into_iter()
            .find(|files| !before.contains(files))
            .expect("a new file pane")
    }

    /// Open a terminal linked with `source`, as its menu item does, and hand
    /// back the new terminal.
    fn open_linked_terminal(
        workspace: &Entity<Workspace>,
        source: EntityId,
        cx: &mut VisualTestContext,
    ) -> Entity<TerminalPanel> {
        let before = terminal_panels(workspace, cx);
        cx.dispatch_action(OpenLinkedTerminal(source));
        cx.run_until_parked();
        terminal_panels(workspace, cx)
            .into_iter()
            .find(|terminal| !before.contains(terminal))
            .expect("a new terminal")
    }

    /// The number of `terminal`'s link, while it has someone to follow.
    fn terminal_link(terminal: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> Option<u32> {
        cx.update(|_window, cx| {
            let link = terminal.read(cx).link.as_ref()?;
            link.is_live(terminal.entity_id()).then_some(link.id)
        })
    }

    /// The number of `files`' link, while it has someone to follow.
    fn files_link(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> Option<u32> {
        cx.update(|_window, cx| {
            let link = files.read(cx).link.as_ref()?;
            link.is_live(files.entity_id()).then_some(link.id)
        })
    }

    /// From a terminal's menu: a file pane opens beside it, in the shell's
    /// directory, and both show the same link number.
    #[gpui::test]
    fn a_terminal_opens_a_linked_file_pane(cx: &mut TestAppContext) {
        let (workspace, _files, terminal, cx) = workspace(cx);
        let linked = open_linked_files(&workspace, terminal.entity_id(), cx);

        assert_eq!(group_panels(&workspace, cx).len(), 3, "a group of its own");
        assert_eq!(
            group_panels(&workspace, cx)[2],
            linked.entity_id(),
            "right of the terminal's group"
        );
        assert_eq!(cwd(&linked, cx), PathBuf::from("/"), "where the shell is");
        let link = terminal_link(&terminal, cx);
        assert!(link.is_some());
        assert_eq!(link, files_link(&linked, cx), "the same link at both ends");
    }

    /// The shell's moves reach its linked file pane, and only that one.
    #[gpui::test]
    fn a_linked_file_pane_follows_the_shell(cx: &mut TestAppContext) {
        let (workspace, files, terminal, cx) = workspace(cx);
        let linked = open_linked_files(&workspace, terminal.entity_id(), cx);

        cx.update(|_window, cx| {
            terminal.update(cx, |_, cx| cx.emit(TerminalMoved(PathBuf::from("/tmp"))))
        });
        cx.run_until_parked();
        assert_eq!(cwd(&linked, cx), PathBuf::from("/tmp"));
        assert_eq!(
            cwd(&files, cx),
            PathBuf::from("/"),
            "an unlinked pane stays"
        );
    }

    /// From a file pane's menu: a terminal opens beside it, in its
    /// directory, linked with it.
    #[gpui::test]
    fn a_file_pane_opens_a_linked_terminal(cx: &mut TestAppContext) {
        let (workspace, files, _terminal, cx) = workspace(cx);
        cx.update(|window, cx| files.read(cx).focus.clone().focus(window, cx));
        let linked = open_linked_terminal(&workspace, files.entity_id(), cx);

        assert_eq!(
            group_panels(&workspace, cx)[1],
            linked.entity_id(),
            "right of the file pane's group"
        );
        let start = cx.update(|_window, cx| linked.read(cx).start_dir.clone());
        assert_eq!(start.as_deref(), Some(Path::new("/")));
        assert!(files_link(&files, cx).is_some());
        assert_eq!(terminal_link(&linked, cx), files_link(&files, cx));
    }

    /// Panes of one kind link too, and a pane opened from a linked one joins
    /// its group: here two file panes and a terminal. A move by any reaches
    /// all the others, and a pane outside the group stays.
    #[gpui::test]
    fn a_link_holds_any_number_of_panes(cx: &mut TestAppContext) {
        let (workspace, files, terminal, cx) = workspace(cx);
        let second = open_linked_files(&workspace, files.entity_id(), cx);
        let third = open_linked_terminal(&workspace, second.entity_id(), cx);
        let link = files_link(&files, cx);
        assert!(link.is_some());
        assert_eq!(files_link(&second, cx), link);
        assert_eq!(terminal_link(&third, cx), link, "one group, not two");
        assert_eq!(terminal_link(&terminal, cx), None);

        let id = third.entity_id().as_u64().to_string();
        assert_eq!(
            message(&workspace, &["shell-ready".into(), id.clone()], cx),
            Ok(String::new())
        );
        cx.update(|_window, cx| {
            files.update(cx, |files, cx| files.navigate_to(PathBuf::from("/tmp"), cx))
        });
        cx.run_until_parked();
        assert_eq!(cwd(&second, cx), PathBuf::from("/tmp"));
        assert_eq!(
            message(&workspace, &["take-cd".into(), id], cx),
            Ok("/tmp".to_string()),
            "the terminal's shell is asked too"
        );

        cx.update(|_window, cx| {
            third.update(cx, |_, cx| cx.emit(TerminalMoved(PathBuf::from("/usr"))))
        });
        cx.run_until_parked();
        assert_eq!(cwd(&files, cx), PathBuf::from("/usr"));
        assert_eq!(cwd(&second, cx), PathBuf::from("/usr"));
    }

    /// Two terminals link: one's move is asked of the other's shell.
    #[gpui::test]
    fn two_terminals_link(cx: &mut TestAppContext) {
        let (workspace, _files, terminal, cx) = workspace(cx);
        let linked = open_linked_terminal(&workspace, terminal.entity_id(), cx);
        assert!(terminal_link(&terminal, cx).is_some());
        assert_eq!(terminal_link(&linked, cx), terminal_link(&terminal, cx));

        let id = linked.entity_id().as_u64().to_string();
        message(&workspace, &["shell-ready".into(), id.clone()], cx).unwrap();
        cx.update(|_window, cx| {
            terminal.update(cx, |_, cx| cx.emit(TerminalMoved(PathBuf::from("/tmp"))))
        });
        cx.run_until_parked();
        assert_eq!(
            message(&workspace, &["take-cd".into(), id], cx),
            Ok("/tmp".to_string())
        );
    }

    /// A pane moved by its link does not pass the move on, so it is not sent
    /// back to where it came from, nor twice to the rest.
    #[gpui::test]
    fn a_followed_move_is_not_passed_on(cx: &mut TestAppContext) {
        let (workspace, files, _terminal, cx) = workspace(cx);
        let second = open_linked_files(&workspace, files.entity_id(), cx);
        let reported = Rc::new(Cell::new(0));
        cx.update(|_window, cx| {
            let reported = reported.clone();
            cx.subscribe(&second, move |_, _: &FilesMoved, _| {
                reported.set(reported.get() + 1)
            })
            .detach();
        });
        cx.update(|_window, cx| {
            files.update(cx, |files, cx| files.navigate_to(PathBuf::from("/tmp"), cx))
        });
        cx.run_until_parked();
        assert_eq!(cwd(&second, cx), PathBuf::from("/tmp"));
        assert_eq!(reported.get(), 0);
    }

    /// Closing a pane takes it out of its group. The last one left stops
    /// showing the link, and can start another.
    #[gpui::test]
    fn closing_a_pane_leaves_its_link(cx: &mut TestAppContext) {
        let (workspace, _files, terminal, cx) = workspace(cx);
        let linked = open_linked_files(&workspace, terminal.entity_id(), cx);
        let id = linked.entity_id();
        drop(linked);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.remove_panel(id, window, cx))
        });
        cx.run_until_parked();

        assert_eq!(
            terminal_link(&terminal, cx),
            None,
            "the file pane is gone, and the link with it"
        );
        open_linked_files(&workspace, terminal.entity_id(), cx);
        assert!(terminal_link(&terminal, cx).is_some());
    }

    fn message(
        workspace: &Entity<Workspace>,
        words: &[String],
        cx: &mut VisualTestContext,
    ) -> Result<String, String> {
        let reply = cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_message(words, window, cx)
            })
        });
        cx.run_until_parked();
        reply
    }

    /// Two links and an unlinked pane, side by side: `x` a file pane and a
    /// terminal, `y` two file panes.
    const LINKED: &str = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/", link = "x" } }] },
          { tabs = [{ terminal = { dir = "/", shell = "/bin/cat", link = "x" } }] },
          { tabs = [{ files = { dir = "/", link = "y" } }] },
          { tabs = [{ files = { dir = "/", link = "y" } }] },
          { tabs = [{ files = { dir = "/" } }] },
        ]
    "#;

    /// The number of the link the panel `panel` is in, while it has someone
    /// to follow.
    fn link_of(
        workspace: &Entity<Workspace>,
        panel: EntityId,
        cx: &mut VisualTestContext,
    ) -> Option<u32> {
        cx.update(|_window, cx| {
            let view = workspace
                .read(cx)
                .dock
                .read(cx)
                .panel(PanelId::from(panel))?
                .view();
            let link = match view.downcast::<TerminalPanel>() {
                Ok(terminal) => terminal.read(cx).link.clone(),
                Err(view) => view.downcast::<FilesPanel>().ok()?.read(cx).link.clone(),
            }?;
            link.is_live(panel).then_some(link.id)
        })
    }

    /// The link names a save would write, pane by pane in reading order.
    fn saved_links(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<Option<String>> {
        fn collect(node: &layout::Node, found: &mut Vec<Option<String>>) {
            match node {
                layout::Node::Tabs(layout::Group { tabs, .. }) => {
                    found.extend(tabs.iter().map(|tab| tab.link.clone()))
                }
                layout::Node::Split { children, .. } => {
                    for (_, child) in children {
                        collect(child, found);
                    }
                }
            }
        }
        let root = cx
            .update(|_window, cx| workspace.read(cx).layout_root(cx))
            .expect("a root");
        let mut found = Vec::new();
        collect(&root, &mut found);
        found
    }

    /// The panes a layout gives one name are linked, each name a group of
    /// its own; a save writes them back, named 1 and 2 in reading order.
    #[gpui::test]
    fn a_layout_links_panes_and_a_save_keeps_the_links(cx: &mut TestAppContext) {
        let (workspace, _, cx) = super::layouts::workspace_from(cx, LINKED);
        let panels = group_panels(&workspace, cx);
        let links: Vec<_> = panels
            .iter()
            .map(|panel| link_of(&workspace, *panel, cx))
            .collect();
        assert!(links[0].is_some());
        assert_eq!(links[1], links[0], "x: the file pane and the terminal");
        assert!(links[2].is_some());
        assert_eq!(links[3], links[2], "y: the two file panes");
        assert_ne!(links[2], links[0], "two links, not one");
        assert_eq!(links[4], None);

        let one = Some("1".to_string());
        let two = Some("2".to_string());
        assert_eq!(
            saved_links(&workspace, cx),
            [one.clone(), one, two.clone(), two, None]
        );
    }

    /// A pane whose link has nobody else left in the dock is saved without
    /// it: the others float, which a layout leaves out.
    #[gpui::test]
    fn a_link_with_its_others_afloat_is_not_saved(cx: &mut TestAppContext) {
        let (workspace, _, cx) = super::layouts::workspace_from(cx, LINKED);
        let panels = group_panels(&workspace, cx);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.float_panel(panels[3], window, cx)
            })
        });
        cx.run_until_parked();

        let one = Some("1".to_string());
        assert_eq!(saved_links(&workspace, cx), [one.clone(), one, None, None]);
    }

    /// A linked file pane's move waits in the terminal for its shell to take,
    /// once the shell has said it runs the script, and is taken once.
    #[gpui::test]
    fn a_shell_takes_the_file_panes_move(cx: &mut TestAppContext) {
        let (workspace, _files, terminal, cx) = workspace(cx);
        let linked = open_linked_files(&workspace, terminal.entity_id(), cx);
        let id = terminal.entity_id().as_u64().to_string();
        let say = |words: &[&str]| {
            words
                .iter()
                .map(|word| word.to_string())
                .collect::<Vec<_>>()
        };
        let move_files = |dir: &str, cx: &mut VisualTestContext| {
            cx.update(|_window, cx| {
                linked.update(cx, |files, cx| files.navigate_to(PathBuf::from(dir), cx))
            });
            cx.run_until_parked();
        };

        move_files("/tmp", cx);
        assert_eq!(
            message(&workspace, &say(&["take-cd", &id]), cx),
            Ok(String::new()),
            "nothing is asked of a shell that has not said it runs the script"
        );

        assert_eq!(
            message(&workspace, &say(&["shell-ready", &id]), cx),
            Ok(String::new())
        );
        move_files("/usr", cx);
        move_files("/var", cx);
        assert_eq!(
            message(&workspace, &say(&["take-cd", &id]), cx),
            Ok("/var".to_string()),
            "the latest move"
        );
        assert_eq!(
            message(&workspace, &say(&["take-cd", &id]), cx),
            Ok(String::new()),
            "taken once"
        );
        assert!(
            message(&workspace, &say(&["take-cd", "999999"]), cx)
                .is_err_and(|err| err.contains("no terminal"))
        );
    }
}

mod attachments {
    //! Panes attached to others: what closes with what, choosing them, and
    //! keeping them in a layout.

    use super::layouts::{group_panels, workspace_from};
    use super::*;
    use crate::actions::workspace::AttachTo;
    use crate::layout;

    /// A file pane attached to the terminal beside it, and an unattached
    /// file pane.
    const HELPER: &str = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/", attached-to = ["term"] } }] },
          { tabs = [{ terminal = { dir = "/", shell = "/bin/cat", name = "term" } }] },
          { tabs = [{ files = { dir = "/" } }] },
        ]
    "#;

    /// Three terminals in a ring: each closes with the next.
    const RING: &str = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ terminal = { shell = "/bin/cat", name = "a", attached-to = ["b"] } }] },
          { tabs = [{ terminal = { shell = "/bin/cat", name = "b", attached-to = ["c"] } }] },
          { tabs = [{ terminal = { shell = "/bin/cat", name = "c", attached-to = ["a"] } }] },
          { tabs = [{ files = { dir = "/" } }] },
        ]
    "#;

    fn close(workspace: &Entity<Workspace>, panel: EntityId, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.remove_panel(panel, window, cx)
            })
        });
        cx.run_until_parked();
    }

    /// Closing the terminal takes the file pane attached to it, and only
    /// that one; closing the file pane leaves the terminal.
    #[gpui::test]
    fn an_attached_pane_closes_with_its_pane_and_not_the_other_way(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, HELPER);
        let [_helper, terminal, other] = group_panels(&workspace, cx)[..] else {
            panic!("three panes");
        };
        close(&workspace, terminal, cx);
        assert_eq!(group_panels(&workspace, cx), [other], "the helper went too");

        let (workspace, _, cx) = workspace_from(cx, HELPER);
        let [helper_again, terminal_again, _] = group_panels(&workspace, cx)[..] else {
            panic!("three panes");
        };
        close(&workspace, helper_again, cx);
        assert!(
            group_panels(&workspace, cx).contains(&terminal_again),
            "the terminal stays"
        );
    }

    /// In a ring, closing any one closes them all, and nothing else.
    #[gpui::test]
    fn a_ring_closes_together(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, RING);
        let panes = group_panels(&workspace, cx);
        close(&workspace, panes[1], cx);
        assert_eq!(group_panels(&workspace, cx), [panes[3]]);
    }

    /// Attach To… lists the other panes, marking the ones attached already;
    /// choosing one attaches it, and choosing it again detaches it.
    #[gpui::test]
    fn attach_to_toggles_the_chosen_pane(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, HELPER);
        let [helper, terminal, other] = group_panels(&workspace, cx)[..] else {
            panic!("three panes");
        };
        let offered = |cx: &mut VisualTestContext| {
            cx.update(|_window, cx| {
                workspace
                    .read(cx)
                    .palette
                    .as_ref()
                    .map(|palette| palette.titles(cx))
            })
        };
        let attached = |to: EntityId, cx: &mut VisualTestContext| {
            cx.update(|_window, cx| workspace.read(cx).attachments.is_attached(helper, to))
        };

        cx.dispatch_action(AttachTo(helper));
        cx.run_until_parked();
        let titles = offered(cx).expect("the palette is open");
        assert_eq!(titles.len(), 2, "the others: {titles:?}");
        assert!(titles[0].starts_with("✓ Terminal"), "{titles:?}");
        assert!(titles[1].starts_with("   File pane in /"), "{titles:?}");

        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run_palette(1, window, cx))
        });
        assert!(attached(other, cx), "attached to the other file pane");
        assert!(attached(terminal, cx), "and still to the terminal");

        cx.dispatch_action(AttachTo(helper));
        cx.run_until_parked();
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run_palette(0, window, cx))
        });
        assert!(!attached(terminal, cx), "chosen again, detached");
    }

    /// The attachments, as a save writes them: each pane's name and what
    /// it is attached to, pane by pane in reading order.
    fn saved(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<(Option<String>, Vec<String>)> {
        let root = cx
            .update(|_window, cx| workspace.read(cx).layout_root(cx))
            .expect("a root");
        let mut found = Vec::new();
        let mut walk = vec![&root];
        while let Some(node) = walk.pop() {
            match node {
                layout::Node::Tabs(layout::Group { tabs, .. }) => found.extend(
                    tabs.iter()
                        .map(|tab| (tab.name.clone(), tab.attached_to.clone())),
                ),
                layout::Node::Split { children, .. } => {
                    walk.extend(children.iter().rev().map(|(_, child)| child))
                }
            }
        }
        found
    }

    /// A save names only the panes attached to, numbered in reading order,
    /// and reads back as the same attachments.
    #[gpui::test]
    fn a_save_keeps_the_attachments(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, RING);
        let name = |n: &str| Some(n.to_string());
        let list = |n: &str| vec![n.to_string()];
        assert_eq!(
            saved(&workspace, cx),
            [
                (name("1"), list("2")),
                (name("2"), list("3")),
                (name("3"), list("1")),
                (None, vec![]),
            ]
        );
    }

    /// An attachment to a floating pane is left out of a save, since the
    /// floating pane is, and so is the floating pane's name.
    #[gpui::test]
    fn an_attachment_to_a_floating_pane_is_not_saved(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, HELPER);
        let panes = group_panels(&workspace, cx);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.float_panel(panes[1], window, cx)
            })
        });
        cx.run_until_parked();
        assert_eq!(saved(&workspace, cx), [(None, vec![]), (None, vec![])]);
    }
}

mod sends {
    //! Panes sending their moves one way: who follows whom, the last focused
    //! choosing where a move goes, and keeping it in a layout.

    use super::layouts::{group_panels, workspace_from};
    use super::*;
    use crate::actions::workspace::{SendMovesTo, SplitPane};
    use crate::layout;

    /// Two file panes in different directories, each sending to a terminal,
    /// which sends to the one of them focused last.
    const TWO_TO_ONE: &str = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/", name = "a", sends-to = ["t"] } }] },
          { tabs = [{ files = { dir = "/tmp", name = "b", sends-to = ["t"] } }] },
          { tabs = [{ terminal = { dir = "/usr", shell = "/bin/cat", name = "t", sends-to = ["a", "b"], send = "last-focused" } }] },
        ]
    "#;

    struct Panes {
        a: Entity<FilesPanel>,
        b: Entity<FilesPanel>,
        t: Entity<TerminalPanel>,
    }

    fn panes(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Panes {
        let ids = group_panels(workspace, cx);
        cx.update(|_window, cx| {
            let dock = workspace.read(cx).dock.read(cx);
            let view = |ix: usize| dock.panel(PanelId::from(ids[ix])).expect("docked").view();
            Panes {
                a: view(0).downcast().expect("a file pane"),
                b: view(1).downcast().expect("a file pane"),
                t: view(2).downcast().expect("a terminal"),
            }
        })
    }

    fn cwd(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> PathBuf {
        cx.update(|_window, cx| files.read(cx).cwd(cx))
    }

    /// Give `focus` the keyboard, in a window that is active: only then does
    /// gpui report the focus moving in.
    fn focus(focus: FocusHandle, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            focus.focus(window, cx);
            window.refresh();
        });
        cx.run_until_parked();
    }

    fn say(workspace: &Entity<Workspace>, words: &[&str], cx: &mut VisualTestContext) -> String {
        let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
        let reply = cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_message(&words, window, cx)
            })
        });
        cx.run_until_parked();
        reply.expect("a reply")
    }

    /// The terminal is asked to go where the file pane focused last is, and
    /// its own move reaches only that file pane.
    #[gpui::test]
    fn the_last_focused_file_pane_and_the_terminal_follow_each_other(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
        let Panes { a, b, t } = panes(&workspace, cx);
        let id = t.entity_id().as_u64().to_string();
        say(&workspace, &["shell-ready", &id], cx);

        focus(cx.update(|_window, cx| b.read(cx).focus.clone()), cx);
        assert_eq!(
            say(&workspace, &["take-cd", &id], cx),
            "/tmp",
            "focusing b sends it"
        );
        focus(cx.update(|_window, cx| a.read(cx).focus.clone()), cx);
        assert_eq!(say(&workspace, &["take-cd", &id], cx), "/", "then a");

        cx.update(|_window, cx| t.update(cx, |_, cx| cx.emit(TerminalMoved("/var".into()))));
        cx.run_until_parked();
        assert_eq!(cwd(&a, cx), PathBuf::from("/var"), "a was focused last");
        assert_eq!(cwd(&b, cx), PathBuf::from("/tmp"), "b stays");
    }

    /// One way: a file pane's move reaches the terminal, and not the other
    /// file pane, which a does not send to.
    #[gpui::test]
    fn a_move_goes_only_where_it_is_sent(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
        let Panes { a, b, t } = panes(&workspace, cx);
        let id = t.entity_id().as_u64().to_string();
        say(&workspace, &["shell-ready", &id], cx);

        cx.update(|_window, cx| a.update(cx, |a, cx| a.navigate_to("/etc".into(), cx)));
        cx.run_until_parked();
        assert_eq!(say(&workspace, &["take-cd", &id], cx), "/etc");
        assert_eq!(cwd(&b, cx), PathBuf::from("/tmp"));
    }

    /// Send Moves To… lists how moves go first, then the other panes, each
    /// marked when sent to; choosing a row toggles it.
    #[gpui::test]
    fn send_moves_to_toggles_its_rows(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
        let Panes { a, t, .. } = panes(&workspace, cx);
        let titles = |cx: &mut VisualTestContext| {
            cx.update(|_window, cx| {
                workspace
                    .read(cx)
                    .palette
                    .as_ref()
                    .map(|palette| palette.titles(cx))
                    .expect("the palette is open")
            })
        };
        let choose = |row: usize, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| workspace.run_palette(row, window, cx))
            });
        };

        cx.dispatch_action(SendMovesTo(t.entity_id()));
        cx.run_until_parked();
        let rows = titles(cx);
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(rows[0].starts_with("✓ Only to the one"), "{rows:?}");
        assert!(rows[1].starts_with("✓ File pane in /"), "{rows:?}");
        assert!(rows[2].starts_with("✓ File pane in /tmp"), "{rows:?}");

        choose(0, cx);
        let (only, to_a) = cx.update(|_window, cx| {
            let sends = &workspace.read(cx).sends;
            (
                sends.is_last_focused_only(t.entity_id()),
                sends.sends_to(t.entity_id(), a.entity_id()),
            )
        });
        assert!(!only, "now to all of them");
        assert!(to_a);

        cx.dispatch_action(SendMovesTo(t.entity_id()));
        cx.run_until_parked();
        choose(1, cx);
        let to_a = cx.update(|_window, cx| {
            workspace
                .read(cx)
                .sends
                .sends_to(t.entity_id(), a.entity_id())
        });
        assert!(!to_a, "a chosen again: no longer sent to");
    }

    /// A save writes the sends back, naming the panes sent to, and reads
    /// back as what it was.
    #[gpui::test]
    fn a_save_keeps_the_sends(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
        let root = cx
            .update(|_window, cx| workspace.read(cx).layout_root(cx))
            .expect("a root");
        let layout::Node::Split { children, .. } = &root else {
            panic!("a split");
        };
        let tabs: Vec<_> = children
            .iter()
            .map(|(_, node)| match node {
                layout::Node::Tabs(layout::Group { tabs, .. }) => tabs[0].clone(),
                layout::Node::Split { .. } => panic!("groups"),
            })
            .collect();
        let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!(tabs[0].name.as_deref(), Some("1"));
        assert_eq!(tabs[0].sends_to, names(&["3"]));
        assert_eq!(tabs[1].sends_to, names(&["3"]));
        assert_eq!(tabs[2].sends_to, names(&["1", "2"]));
        assert_eq!(tabs[2].send, layout::Send::LastFocused);
        assert_eq!(tabs[0].send, layout::Send::All);

        let text = layout::replace_root(layout::BUILTIN, &root).unwrap();
        assert_eq!(layout::Layout::parse(&text).unwrap().root, root, "{text}");
    }

    /// A terminal sending to one file pane, or to two at once, and the first
    /// file pane sending to the terminal.
    fn sending(to: &str, send: &str) -> String {
        format!(
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              {{ tabs = [{{ files = {{ dir = "/tmp", name = "a", sends-to = ["t"] }} }}] }},
              {{ tabs = [{{ files = {{ dir = "/", name = "b" }} }}] }},
              {{ tabs = [{{ terminal = {{ shell = "/bin/cat", name = "t", sends-to = {to}, send = "{send}" }} }}] }},
            ]
            "#
        )
    }

    /// Splitting a file pane the terminal sends to opens another beside it,
    /// in its directory, and the terminal then sends to the one of the two
    /// focused last, while the new pane sends to the terminal as the first
    /// does.
    #[gpui::test]
    fn a_split_pane_joins_what_is_sent_to_the_pane(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, &sending(r#"["a"]"#, "all"));
        let Panes { a, b, t } = panes(&workspace, cx);
        cx.dispatch_action(SplitPane(a.entity_id()));
        cx.run_until_parked();

        let ids = group_panels(&workspace, cx);
        assert_eq!(ids.len(), 4, "a pane more");
        assert_eq!(ids[0], a.entity_id());
        let new = ids[1];
        assert_eq!(ids[2..], [b.entity_id(), t.entity_id()], "beside a");
        let (dir, targets, only, new_targets) = cx.update(|_window, cx| {
            let workspace = workspace.read(cx);
            let dock = workspace.dock.read(cx);
            let files: Entity<FilesPanel> = dock
                .panel(PanelId::from(new))
                .expect("docked")
                .view()
                .downcast()
                .expect("a file pane, like a");
            (
                files.read(cx).cwd(cx),
                workspace.sends.targets(t.entity_id()).collect::<Vec<_>>(),
                workspace.sends.is_last_focused_only(t.entity_id()),
                workspace.sends.targets(new).collect::<Vec<_>>(),
            )
        });
        assert_eq!(dir, PathBuf::from("/tmp"), "where a is");
        assert_eq!(targets, [a.entity_id(), new]);
        assert!(only, "to the one focused last");
        assert_eq!(new_targets, [t.entity_id()], "and it sends where a does");
    }

    /// A terminal that sends to two panes at once wants both to follow, so
    /// a pane it sends to cannot be split; one sending to the last focused
    /// already can.
    #[gpui::test]
    fn a_pane_sent_to_with_others_at_once_cannot_split(cx: &mut TestAppContext) {
        let (workspace, _, cx) = workspace_from(cx, &sending(r#"["a", "b"]"#, "all"));
        let Panes { a, .. } = panes(&workspace, cx);
        assert!(!cx.update(|_window, cx| workspace.read(cx).can_split(a.entity_id())));
        cx.dispatch_action(SplitPane(a.entity_id()));
        cx.run_until_parked();
        assert_eq!(group_panels(&workspace, cx).len(), 3, "nothing opened");

        let (workspace, _, cx) = workspace_from(cx, &sending(r#"["a", "b"]"#, "last-focused"));
        let Panes { a, .. } = panes(&workspace, cx);
        assert!(cx.update(|_window, cx| workspace.read(cx).can_split(a.entity_id())));
    }
}

mod kept_groups {
    //! Tab groups a layout keeps when their tabs are gone, and the layout's
    //! own key bindings that open a pane in a group it named.

    use super::layouts::{group_panels, workspace_from};
    use super::*;
    use crate::actions::workspace::NewTerminalIn;
    use crate::keymap::Binding;
    use crate::layout::{self, Layout};
    use gpui::{Bounds, Pixels};
    use gpui_kit::component::dock::PaneRef;
    use std::borrow::Cow;

    /// The workspace `text` builds, with `cat` for the terminals it opens
    /// later as well: a shell's prompt would arrive from the pty's reader
    /// thread, which the test scheduler refuses.
    fn workspace<'a>(
        cx: &'a mut TestAppContext,
        text: &str,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings {
                terminal: crate::settings::TerminalSettings {
                    shell: Some("/bin/cat".into()),
                    ..Default::default()
                },
                ..Default::default()
            })
        });
        let (workspace, _, cx) = workspace_from(cx, text);
        (workspace, cx)
    }

    /// A kept group "side" with one file pane, beside a terminal.
    const SIDE: &str = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { name = "side", keep = true, tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ terminal = { shell = "/bin/cat" } }] },
        ]
    "#;

    /// What each tab group holds, in reading order: `files`, `terminal`, or
    /// `empty` for a kept group's stand-in.
    fn contents(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Vec<Vec<&'static str>> {
        cx.update(|_window, cx| {
            let dock = workspace.read(cx).dock.read(cx);
            let mut found = Vec::new();
            if let Some(tree) = dock.layout(DockPlacement::Center) {
                tree.root().walk(&mut |node| {
                    if let PaneRef::Tabs { panels, .. } = node.kind() {
                        found.push(
                            panels
                                .iter()
                                .map(|panel| {
                                    let view = dock.panel(*panel).expect("docked").view();
                                    if view.clone().downcast::<TerminalPanel>().is_ok() {
                                        "terminal"
                                    } else if view.downcast::<FilesPanel>().is_ok() {
                                        "files"
                                    } else {
                                        "empty"
                                    }
                                })
                                .collect(),
                        );
                    }
                });
            }
            found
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

    /// Closing a kept group's last tab leaves the group, holding its empty
    /// stand-in; a tab opened there takes the stand-in's place.
    #[gpui::test]
    fn a_kept_group_outlives_its_last_tab(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, SIDE);
        let files = group_panels(&workspace, cx)[0];
        close(&workspace, files, cx);
        assert_eq!(contents(&workspace, cx), [vec!["empty"], vec!["terminal"]]);

        cx.dispatch_action(NewTerminalIn {
            group: "side".into(),
        });
        cx.run_until_parked();
        assert_eq!(
            contents(&workspace, cx),
            [vec!["terminal"], vec!["terminal"]]
        );
    }

    /// An unkept group goes with its last tab, as before.
    #[gpui::test]
    fn an_unkept_group_goes(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, &SIDE.replace("keep = true, ", ""));
        let files = group_panels(&workspace, cx)[0];
        close(&workspace, files, cx);
        assert_eq!(contents(&workspace, cx), [vec!["terminal"]]);
    }

    /// A kept group may start with no tabs at all, and keeps no stand-in
    /// once a tab is there.
    #[gpui::test]
    fn a_kept_group_can_start_empty(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(
            cx,
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              { name = "side", keep = true, tabs = [] },
              { tabs = [{ terminal = { shell = "/bin/cat" } }] },
            ]
            "#,
        );
        assert_eq!(contents(&workspace, cx), [vec!["empty"], vec!["terminal"]]);
        cx.dispatch_action(NewTerminalIn {
            group: "side".into(),
        });
        cx.run_until_parked();
        assert_eq!(
            contents(&workspace, cx),
            [vec!["terminal"], vec!["terminal"]]
        );
    }

    /// Dragged by the real pointer onto the other group, the last tab of a
    /// kept group leaves the group behind, empty.
    #[gpui::test]
    fn dragging_the_last_tab_out_keeps_the_group(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, SIDE);
        let bounds: Vec<Bounds<Pixels>> = cx.update(|_window, cx| {
            let workspace = workspace.read(cx);
            tab_groups(workspace.dock.read(cx))
                .into_iter()
                .map(|node| workspace.drop_zones.bounds(node).expect("drawn"))
                .collect()
        });
        let close = cx.debug_bounds("title-button-×").expect("a tab drawn");
        let own = bounds
            .iter()
            .find(|each| each.contains(&close.center()))
            .expect("the × is in a group");
        let grab = bounds[0].origin + gpui::Point::new(px(24.0), close.center().y - own.top());
        drag_and_release(cx, grab, bounds[1].center(), Modifiers::none());
        assert_eq!(
            contents(&workspace, cx),
            [vec!["empty"], vec!["terminal", "files"]]
        );
    }

    /// The layout's own key binding opens a terminal in the group it names,
    /// though that group has no tabs left.
    #[gpui::test]
    fn a_layout_key_opens_a_terminal_in_its_group(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, SIDE);
        cx.update(|_window, cx| {
            let row = Binding {
                keys: Cow::Borrowed("ctrl-alt-t"),
                action: Cow::Borrowed("workspace::NewTerminalIn"),
                context: Cow::Borrowed("Workspace"),
                args: Some(toml::from_str("group = \"side\"").unwrap()),
                steps: Vec::new(),
            };
            crate::keymap::install(&[row], cx).expect("the row loads");
        });
        let files = group_panels(&workspace, cx)[0];
        close(&workspace, files, cx);
        let terminal = group_panels(&workspace, cx)[1];
        cx.update(|window, cx| {
            window.activate_window();
            let focus = workspace
                .read(cx)
                .dock
                .read(cx)
                .panel(PanelId::from(terminal))
                .expect("docked")
                .view();
            let focus = focus
                .downcast::<TerminalPanel>()
                .expect("a terminal")
                .read(cx)
                .focus
                .clone();
            focus.focus(window, cx);
        });
        cx.simulate_keystrokes("ctrl-alt-t");
        cx.run_until_parked();
        assert_eq!(
            contents(&workspace, cx),
            [vec!["terminal"], vec!["terminal"]]
        );
    }

    /// A save writes a kept group back with its name and `keep`, with no
    /// tabs while it has none, and leaves its stand-in out.
    #[gpui::test]
    fn a_save_keeps_a_kept_group(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, SIDE);
        let files = group_panels(&workspace, cx)[0];
        close(&workspace, files, cx);
        let root = cx
            .update(|_window, cx| workspace.read(cx).layout_root(cx))
            .expect("a root");
        let layout::Node::Split { children, .. } = &root else {
            panic!("a split, as on screen");
        };
        let layout::Node::Tabs(group) = &children[0].1 else {
            panic!("a group");
        };
        assert_eq!(group.name.as_deref(), Some("side"));
        assert!(group.keep);
        assert!(group.tabs.is_empty());
        let text = layout::replace_root(layout::BUILTIN, &root).unwrap();
        assert_eq!(Layout::parse(&text).unwrap().root, root, "{text}");
    }
}

mod hidden_groups {
    //! Tab groups hidden and shown again by name: where the space goes, where
    //! the keyboard goes, and what a layout says of it.

    use super::layouts::group_panels;
    use super::*;
    use crate::actions::workspace::{NewTerminalIn, ToggleGroup};
    use crate::layout::{self, Layout};
    use gpui::{Bounds, Pixels};

    /// A file pane, beside a terminal in a group named "side" taking 30%.
    const SIDE: &str = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { size = "30%", name = "side", tabs = [{ terminal = { shell = "/bin/cat" } }] },
        ]
    "#;

    fn workspace<'a>(
        cx: &'a mut TestAppContext,
        text: &str,
    ) -> (Entity<Workspace>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(crate::settings::Settings {
                terminal: crate::settings::TerminalSettings {
                    shell: Some("/bin/cat".into()),
                    ..Default::default()
                },
                ..Default::default()
            })
        });
        let (workspace, _, cx) = super::layouts::workspace_from(cx, text);
        (workspace, cx)
    }

    /// Where each group the dock draws now is.
    fn drawn(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Bounds<Pixels>> {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            let _ = cx;
        });
        cx.run_until_parked();
        cx.update(|_window, cx| {
            let workspace = workspace.read(cx);
            tab_groups(workspace.dock.read(cx))
                .into_iter()
                .filter(|node| {
                    !workspace
                        .groups
                        .iter()
                        .any(|group| group.node == *node && group.hidden)
                })
                .filter_map(|node| workspace.drop_zones.bounds(node))
                .collect()
        })
    }

    fn toggle(cx: &mut VisualTestContext) {
        cx.dispatch_action(ToggleGroup {
            group: "side".into(),
        });
        cx.run_until_parked();
    }

    fn focus_of(
        workspace: &Entity<Workspace>,
        ix: usize,
        cx: &mut VisualTestContext,
    ) -> FocusHandle {
        let id = group_panels(workspace, cx)[ix];
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .dock
                .read(cx)
                .panel(PanelId::from(id))
                .expect("docked")
                .focus_handle(cx)
        })
    }

    fn has_focus(focus: &FocusHandle, cx: &mut VisualTestContext) -> bool {
        cx.update(|window, cx| focus.contains_focused(window, cx))
    }

    fn focus(focus: &FocusHandle, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            focus.focus(window, cx);
            window.refresh();
        });
        cx.run_until_parked();
    }

    /// Hidden, the group gives its space to the one beside it; shown, it has
    /// its own back.
    #[gpui::test]
    fn a_hidden_group_gives_its_place_and_gets_it_back(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, SIDE);
        let before = drawn(&workspace, cx);
        assert_eq!(before.len(), 2);
        let window = before[0].size.width + before[1].size.width;

        toggle(cx);
        let hidden = drawn(&workspace, cx);
        assert_eq!(hidden.len(), 1, "only the file pane's group is drawn");
        assert!(
            (hidden[0].size.width - window).abs() < px(2.0),
            "{hidden:?} in {window:?}"
        );

        toggle(cx);
        let shown = drawn(&workspace, cx);
        assert_eq!(shown.len(), 2);
        assert!(
            (shown[1].size.width - before[1].size.width).abs() < px(2.0),
            "back to {:?}, was {:?}",
            shown[1].size.width,
            before[1].size.width
        );
    }

    /// Hiding the group that has the keyboard hands it back to the pane that
    /// had it before; showing a group gives it the keyboard.
    #[gpui::test]
    fn the_keyboard_goes_back_where_it_was(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, SIDE);
        let files = focus_of(&workspace, 0, cx);
        let terminal = focus_of(&workspace, 1, cx);
        focus(&files, cx);
        focus(&terminal, cx);

        toggle(cx);
        assert!(has_focus(&files, cx), "back to the file pane");
        toggle(cx);
        assert!(has_focus(&terminal, cx), "into the group shown");
    }

    /// A pane opened in a hidden group is hidden with it: the group stays
    /// hidden until its key shows it, the new pane with it.
    #[gpui::test]
    fn a_pane_opened_in_a_hidden_group_stays_hidden(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, SIDE);
        toggle(cx);
        cx.dispatch_action(NewTerminalIn {
            group: "side".into(),
        });
        cx.run_until_parked();
        assert_eq!(drawn(&workspace, cx).len(), 1, "still hidden");
        toggle(cx);
        assert_eq!(drawn(&workspace, cx).len(), 2);
    }

    /// A layout can start a group hidden, and saves it as it is.
    #[gpui::test]
    fn a_layout_starts_a_group_hidden_and_saves_it_so(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(
            cx,
            &SIDE.replace(r#"name = "side","#, r#"name = "side", hidden = true,"#),
        );
        assert_eq!(drawn(&workspace, cx).len(), 1);
        let root = cx
            .update(|_window, cx| workspace.read(cx).layout_root(cx))
            .expect("a root");
        let layout::Node::Split { children, .. } = &root else {
            panic!("a split");
        };
        let layout::Node::Tabs(group) = &children[1].1 else {
            panic!("a group");
        };
        assert!(group.hidden);
        let text = layout::replace_root(layout::BUILTIN, &root).unwrap();
        assert_eq!(Layout::parse(&text).unwrap().root, root, "{text}");

        toggle(cx);
        assert_eq!(drawn(&workspace, cx).len(), 2);
    }

    /// Every group hidden is still a window with panes in it: it stays.
    #[gpui::test]
    fn hiding_every_group_keeps_the_window(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(
            cx,
            r#"
            version = 1
            [root]
            name = "side"
            tabs = [{ files = { dir = "/" } }]
            "#,
        );
        toggle(cx);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.close_window_if_empty(window, cx)
            })
        });
        cx.run_until_parked();
        assert_eq!(
            group_panels(&workspace, cx).len(),
            1,
            "the pane is still there"
        );
    }

    /// A pane closed while a group is hidden leaves the hidden group its
    /// share: shown again, it comes back as wide as it was.
    #[gpui::test]
    fn a_hidden_group_keeps_its_share_through_a_close(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(
            cx,
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              { tabs = [{ files = { dir = "/" } }] },
              { tabs = [{ files = { dir = "/" } }] },
              { size = "30%", name = "side", tabs = [{ files = { dir = "/" } }] },
            ]
            "#,
        );
        let before = drawn(&workspace, cx);
        let side = before[2].size.width;
        let middle = group_panels(&workspace, cx)[1];
        toggle(cx);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.remove_panel(middle, window, cx)
            })
        });
        cx.run_until_parked();
        toggle(cx);
        let after = drawn(&workspace, cx);
        assert_eq!(after.len(), 2);
        assert!(
            (after[1].size.width - side).abs() < px(2.0),
            "side came back at {:?}, was {side:?}",
            after[1].size.width
        );
    }

    /// A kept group that hides when empty, with a terminal, beside a file
    /// pane.
    const HIDE_EMPTY: &str = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { size = "30%", name = "side", keep = true, hide-empty = true, tabs = [{ terminal = { shell = "/bin/cat" } }] },
        ]
    "#;

    fn hidden_now(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .groups
                .iter()
                .find(|group| group.name.as_deref() == Some("side"))
                .expect("the group")
                .hidden
        })
    }

    /// Its last tab closed, the group hides, the keyboard going back to the
    /// file pane; a tab opened in it stays hidden until the key shows it.
    #[gpui::test]
    fn an_emptied_group_hides(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, HIDE_EMPTY);
        let files = focus_of(&workspace, 0, cx);
        let terminal = focus_of(&workspace, 1, cx);
        focus(&files, cx);
        focus(&terminal, cx);
        let id = group_panels(&workspace, cx)[1];
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.remove_panel(id, window, cx))
        });
        cx.run_until_parked();
        assert!(hidden_now(&workspace, cx));
        assert_eq!(drawn(&workspace, cx).len(), 1);
        assert!(has_focus(&files, cx), "back to the file pane");

        cx.dispatch_action(NewTerminalIn {
            group: "side".into(),
        });
        cx.run_until_parked();
        assert!(hidden_now(&workspace, cx));
        assert!(
            has_focus(&files, cx),
            "the keyboard is not given to a hidden pane"
        );
        toggle(cx);
        assert_eq!(drawn(&workspace, cx).len(), 2);
    }

    /// One that starts empty starts hidden, and is saved so.
    #[gpui::test]
    fn an_empty_group_starts_hidden(cx: &mut TestAppContext) {
        let text = HIDE_EMPTY.replace(
            r#"tabs = [{ terminal = { shell = "/bin/cat" } }]"#,
            "tabs = []",
        );
        let (workspace, cx) = workspace(cx, &text);
        assert!(hidden_now(&workspace, cx));
        let root = cx
            .update(|_window, cx| workspace.read(cx).layout_root(cx))
            .expect("a root");
        let layout::Node::Split { children, .. } = &root else {
            panic!("a split");
        };
        let layout::Node::Tabs(group) = &children[1].1 else {
            panic!("a group");
        };
        assert!(group.hide_empty && group.keep && group.hidden);
    }

    /// While it is empty, its key does not show it: there is nothing in it
    /// to show. Once a tab is in it, the key hides and shows it as before.
    #[gpui::test]
    fn an_empty_group_stays_hidden_through_its_key(cx: &mut TestAppContext) {
        let text = HIDE_EMPTY.replace(
            r#"tabs = [{ terminal = { shell = "/bin/cat" } }]"#,
            "tabs = []",
        );
        let (workspace, cx) = workspace(cx, &text);
        toggle(cx);
        assert!(hidden_now(&workspace, cx), "still hidden");
        assert_eq!(drawn(&workspace, cx).len(), 1);

        cx.dispatch_action(NewTerminalIn {
            group: "side".into(),
        });
        cx.run_until_parked();
        assert!(
            hidden_now(&workspace, cx),
            "a tab opened in it does not show it"
        );
        toggle(cx);
        assert!(!hidden_now(&workspace, cx), "with a tab, the key shows it");
        toggle(cx);
        assert!(hidden_now(&workspace, cx), "and hides it");
    }

    /// Hidden by its key with a tab in it, it stays hidden through changes.
    #[gpui::test]
    fn a_group_hidden_by_its_key_stays_hidden(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, HIDE_EMPTY);
        toggle(cx);
        cx.dispatch_action(crate::actions::workspace::NewFiles);
        cx.run_until_parked();
        assert!(hidden_now(&workspace, cx));
    }

    /// Dragged out by the real pointer, the last tab leaves the group
    /// hidden, and is not hidden itself where it lands.
    #[gpui::test]
    fn dragging_the_last_tab_out_hides_the_group_not_the_tab(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, HIDE_EMPTY);
        let terminal = group_panels(&workspace, cx)[1];
        let bounds = drawn(&workspace, cx);
        let close = cx.debug_bounds("title-button-×").expect("a tab drawn");
        let own = bounds
            .iter()
            .find(|each| each.contains(&close.center()))
            .expect("the × is in a group");
        let grab = bounds[1].origin + gpui::Point::new(px(24.0), close.center().y - own.top());
        drag_and_release(cx, grab, bounds[0].center(), Modifiers::none());

        assert!(hidden_now(&workspace, cx));
        let moved_hidden = cx.update(|_window, cx| {
            let view = workspace
                .read(cx)
                .dock
                .read(cx)
                .panel(PanelId::from(terminal))
                .expect("still docked")
                .view();
            view.downcast::<TerminalPanel>()
                .expect("a terminal")
                .read(cx)
                .hidden
        });
        assert!(!moved_hidden, "the tab that moved is shown where it went");
        assert_eq!(drawn(&workspace, cx).len(), 1);
    }

    /// What the window's key context says of the group "side".
    fn side_keys(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> (Option<String>, Vec<&'static str>) {
        cx.update(|_window, cx| {
            let keys = workspace.read(cx).key_context(cx);
            let flags = ["side-empty", "side-hidden", "side-shown", "side-gone"]
                .into_iter()
                .filter(|flag| keys.contains(flag))
                .collect();
            (keys.get("side-tabs").map(|tabs| tabs.to_string()), flags)
        })
    }

    /// The key context follows the group: its tabs, and whether it is
    /// empty, hidden, shown or gone.
    #[gpui::test]
    fn the_key_context_says_how_a_group_is(cx: &mut TestAppContext) {
        let text = HIDE_EMPTY.replace(
            r#"tabs = [{ terminal = { shell = "/bin/cat" } }]"#,
            "tabs = []",
        );
        let (workspace, cx) = workspace(cx, &text);
        assert_eq!(
            side_keys(&workspace, cx),
            (Some("0".into()), vec!["side-empty", "side-hidden"])
        );
        cx.dispatch_action(NewTerminalIn {
            group: "side".into(),
        });
        cx.run_until_parked();
        assert_eq!(
            side_keys(&workspace, cx),
            (Some("1".into()), vec!["side-hidden"])
        );
        toggle(cx);
        assert_eq!(
            side_keys(&workspace, cx),
            (Some("1".into()), vec!["side-shown"])
        );
    }

    /// An unkept group that loses its last tab is gone, and says so.
    #[gpui::test]
    fn the_key_context_says_a_group_is_gone(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, SIDE);
        let terminal = group_panels(&workspace, cx)[1];
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.remove_panel(terminal, window, cx)
            })
        });
        cx.run_until_parked();
        assert_eq!(
            side_keys(&workspace, cx),
            (Some("0".into()), vec!["side-empty", "side-gone"]),
            "an unkept group goes with its last tab"
        );
    }

    /// One key, two rows on conditions: while "side" is empty it opens a
    /// terminal there and shows it, as steps, and once it has one it hides
    /// and shows the group.
    #[gpui::test]
    fn a_binding_holds_only_where_its_condition_does(cx: &mut TestAppContext) {
        let text = HIDE_EMPTY.replace(
            r#"tabs = [{ terminal = { shell = "/bin/cat" } }]"#,
            "tabs = []",
        );
        let (workspace, cx) = workspace(cx, &text);
        cx.update(|_window, cx| {
            let group = || Some(toml::from_str("group = \"side\"").unwrap());
            let step = |action: &str| crate::keymap::StepRow {
                action: action.into(),
                args: group(),
                context: None,
            };
            let rows = [
                crate::keymap::Binding {
                    keys: "ctrl-alt-t".into(),
                    action: "".into(),
                    context: "Workspace && side.empty".into(),
                    args: None,
                    steps: vec![
                        step("workspace::NewTerminalIn"),
                        step("workspace::ToggleGroup"),
                    ],
                },
                crate::keymap::Binding {
                    keys: "ctrl-alt-t".into(),
                    action: "workspace::ToggleGroup".into(),
                    context: "Workspace && !side.empty".into(),
                    args: group(),
                    steps: Vec::new(),
                },
            ];
            crate::keymap::install(&rows, cx).expect("the rows load");
        });
        let files = focus_of(&workspace, 0, cx);
        focus(&files, cx);

        cx.simulate_keystrokes("ctrl-alt-t");
        cx.run_until_parked();
        assert_eq!(
            side_keys(&workspace, cx).0.as_deref(),
            Some("1"),
            "a terminal opened"
        );
        assert!(!hidden_now(&workspace, cx), "and the group shown");

        cx.simulate_keystrokes("ctrl-alt-t");
        cx.run_until_parked();
        assert!(hidden_now(&workspace, cx), "now the key hides the group");
        assert_eq!(
            side_keys(&workspace, cx).0.as_deref(),
            Some("1"),
            "no second terminal"
        );

        cx.simulate_keystrokes("ctrl-alt-t");
        cx.run_until_parked();
        assert!(!hidden_now(&workspace, cx), "and shows it");
    }

    /// A step's condition is asked just before it runs, after the steps
    /// before it have acted: a step showing the group only while it is
    /// hidden shows it when the group was hidden, and leaves it when not.
    #[gpui::test]
    fn a_step_runs_on_its_condition_as_it_is_then(cx: &mut TestAppContext) {
        let (workspace, cx) = workspace(cx, SIDE);
        cx.update(|_window, cx| {
            let group = || Some(toml::from_str("group = \"side\"").unwrap());
            let row = crate::keymap::Binding {
                keys: "ctrl-alt-t".into(),
                action: "".into(),
                context: "Workspace".into(),
                args: None,
                steps: vec![
                    crate::keymap::StepRow {
                        action: "workspace::NewTerminalIn".into(),
                        args: group(),
                        context: None,
                    },
                    crate::keymap::StepRow {
                        action: "workspace::ToggleGroup".into(),
                        args: group(),
                        context: Some("Workspace && side.hidden".into()),
                    },
                ],
            };
            crate::keymap::install(&[row], cx).expect("the row loads");
        });
        let files = focus_of(&workspace, 0, cx);
        focus(&files, cx);

        cx.simulate_keystrokes("ctrl-alt-t");
        cx.run_until_parked();
        assert_eq!(side_keys(&workspace, cx).0.as_deref(), Some("2"));
        assert!(!hidden_now(&workspace, cx), "shown, it stays shown");

        toggle(cx);
        cx.update(|window, cx| {
            window.activate_window();
            files.focus(window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-alt-t");
        cx.run_until_parked();
        assert_eq!(side_keys(&workspace, cx).0.as_deref(), Some("3"));
        assert!(
            !hidden_now(&workspace, cx),
            "hidden, the second step shows it"
        );
    }
}

mod file_drops {
    //! Dragging a file pane's row onto another file pane: moved there, or
    //! copied with Ctrl, and never written over.

    use super::layouts::workspace_from;
    use super::*;
    use std::fs;
    use std::path::Path;

    /// Directories `a` and `b/sub` for one test, gone again when it ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("termfiles-drop-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("a")).unwrap();
            fs::create_dir_all(dir.join("b/sub")).unwrap();
            fs::write(dir.join("a/note"), "hi").unwrap();
            Self(dir)
        }

        fn path(&self, rest: &str) -> PathBuf {
            self.0.join(rest)
        }

        /// A file pane on `a` beside one on `b`.
        fn layout(&self) -> String {
            format!(
                r#"
                version = 1
                [root]
                split = "horizontal"
                children = [
                  {{ tabs = [{{ files = {{ dir = "{}" }} }}] }},
                  {{ tabs = [{{ files = {{ dir = "{}" }} }}] }},
                ]
                "#,
                self.path("a").display(),
                self.path("b").display()
            )
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Drag what `from` draws onto what `to` draws, `modifiers` held.
    /// (`debug_bounds` takes only a `'static` selector, and these are made
    /// from the test's paths, so they are leaked.)
    fn drag(from: String, to: String, modifiers: Modifiers, cx: &mut VisualTestContext) {
        let (from, to): (&'static str, &'static str) = (from.leak(), to.leak());
        let from = cx.debug_bounds(from).expect("the dragged row").center();
        let to = cx.debug_bounds(to).expect("the drop target").center();
        cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
        cx.simulate_mouse_move(to, Some(MouseButton::Left), modifiers);
        cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
        cx.run_until_parked();
    }

    /// The names a file pane on `dir` lists.
    fn listed(
        workspace: &Entity<Workspace>,
        dir: &Path,
        cx: &mut VisualTestContext,
    ) -> Vec<String> {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .find_map(|panel| match panel {
                    super::super::panel::Panel::Files(files) if files.read(cx).cwd(cx) == dir => {
                        Some(files)
                    }
                    _ => None,
                })
                .expect("a pane on the directory")
                .read(cx)
                .pane
                .read(cx)
                .entries()
                .iter()
                .map(|entry| entry.name.clone())
                .collect()
        })
    }

    fn notice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .notice
                .as_ref()
                .map(|notice| notice.text.to_string())
        })
    }

    #[gpui::test]
    fn a_file_dropped_on_another_pane_moves_there(cx: &mut TestAppContext) {
        let dir = Scratch::new("move");
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());

        drag(
            format!("file-row {}", dir.path("a/note").display()),
            format!("files-header {}", dir.path("b").display()),
            Modifiers::none(),
            cx,
        );

        assert!(!dir.path("a/note").exists());
        assert_eq!(fs::read_to_string(dir.path("b/note")).unwrap(), "hi");
        assert_eq!(listed(&workspace, &dir.path("a"), cx), Vec::<String>::new());
        assert_eq!(listed(&workspace, &dir.path("b"), cx), ["sub", "note"]);
    }

    #[gpui::test]
    fn ctrl_copies_into_the_directory_row_under_the_pointer(cx: &mut TestAppContext) {
        let dir = Scratch::new("copy");
        let (_workspace, _, cx) = workspace_from(cx, &dir.layout());

        drag(
            format!("file-row {}", dir.path("a/note").display()),
            format!("file-row {}", dir.path("b/sub").display()),
            Modifiers::control(),
            cx,
        );

        assert!(dir.path("a/note").exists(), "a copy leaves the original");
        assert_eq!(fs::read_to_string(dir.path("b/sub/note")).unwrap(), "hi");
        assert!(
            !dir.path("b/note").exists(),
            "the row took it, not the pane"
        );
    }

    #[gpui::test]
    fn every_selected_row_goes_with_the_one_dragged(cx: &mut TestAppContext) {
        let dir = Scratch::new("many");
        fs::write(dir.path("a/other"), "").unwrap();
        fs::write(dir.path("a/stays"), "").unwrap();
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());
        let row = |name: &str| -> &'static str {
            format!("file-row {}", dir.path(name).display()).leak()
        };

        // "note" is selected as the first row; Ctrl+click adds "other".
        let other = cx.debug_bounds(row("a/other")).expect("the row").center();
        cx.simulate_click(other, Modifiers::control());
        drag(
            row("a/note").to_string(),
            format!("files-header {}", dir.path("b").display()),
            Modifiers::none(),
            cx,
        );

        assert_eq!(listed(&workspace, &dir.path("a"), cx), ["stays"]);
        assert_eq!(
            listed(&workspace, &dir.path("b"), cx),
            ["sub", "note", "other"]
        );
    }

    /// Press and release the left button twice on what `selector` draws, as
    /// a double click.
    fn double_click(selector: String, cx: &mut VisualTestContext) {
        let at = cx.debug_bounds(selector.leak()).expect("the row").center();
        for click_count in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::none(),
                click_count,
            });
        }
        cx.run_until_parked();
    }

    #[gpui::test]
    fn double_clicking_a_directory_goes_into_it(cx: &mut TestAppContext) {
        let dir = Scratch::new("into");
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());
        double_click(format!("file-row {}", dir.path("b/sub").display()), cx);
        assert_eq!(
            listed(&workspace, &dir.path("b/sub"), cx),
            Vec::<String>::new(),
            "the pane on b is in b/sub"
        );
        assert_eq!(notice(&workspace, cx), None);
    }

    /// A file is handed to the opener; one that cannot be started (or
    /// that fails) says why, in the corner.
    #[gpui::test]
    fn a_file_that_cannot_be_opened_says_why(cx: &mut TestAppContext) {
        let dir = Scratch::new("open");
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());
        cx.update(|_window, cx| {
            let mut settings = crate::settings::Settings::get(cx).clone();
            settings.files.opener = "termfiles-no-such-opener --flag".into();
            cx.set_global(settings);
        });
        double_click(format!("file-row {}", dir.path("a/note").display()), cx);
        let said = notice(&workspace, cx).expect("a notice");
        assert!(
            said.starts_with("cannot open note: termfiles-no-such-opener:"),
            "{said}"
        );
    }

    /// Open With… offers the applications, the default first and the
    /// others after; the row chosen runs with the file, and one that cannot
    /// start says why.
    #[gpui::test]
    fn open_with_runs_the_application_chosen(cx: &mut TestAppContext) {
        use crate::apps::{Choices, DesktopApp};
        let dir = Scratch::new("with");
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());
        let copied = dir.path("b/copied");
        let choices = Choices {
            file_type: Some("text/plain".into()),
            for_type: vec![DesktopApp::new(
                "missing.desktop",
                "Missing",
                "termfiles-no-such-app %f",
                &["text/plain"],
            )],
            has_default: true,
            others: vec![DesktopApp::new(
                "copy.desktop",
                "Copy",
                &format!("cp %f \"{}\"", copied.display()),
                &[],
            )],
        };
        let offer = |cx: &mut VisualTestContext| {
            let (note, choices) = (dir.path("a/note"), choices.clone());
            let from = pane_on(&workspace, &dir.path("a"), cx);
            cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.offer_apps(note, from, choices, window, cx);
                })
            });
        };
        let choose = |row: usize, cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                workspace.update(cx, |workspace, cx| workspace.run_palette(row, window, cx));
            });
            cx.run_until_parked();
        };

        offer(cx);
        let (titles, icons) = cx.update(|_window, cx| {
            let palette = workspace.read(cx).palette.as_ref().expect("the palette");
            (palette.titles(cx), palette.icons(cx))
        });
        assert_eq!(titles, ["Missing (default)", "Other: Copy"]);
        assert_eq!(icons, [Some(None), Some(None)], "an icon column, no icons");
        choose(1, cx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !copied.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the application never ran"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(fs::read_to_string(&copied).unwrap(), "hi");

        offer(cx);
        choose(0, cx);
        let said = notice(&workspace, cx).expect("a notice");
        assert!(
            said.starts_with("cannot open note: termfiles-no-such-app:"),
            "{said}"
        );
    }

    /// The id of the file pane on `dir`.
    fn pane_on(workspace: &Entity<Workspace>, dir: &Path, cx: &mut VisualTestContext) -> EntityId {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .find_map(|panel| match panel {
                    super::super::panel::Panel::Files(files) if files.read(cx).cwd(cx) == dir => {
                        Some(files.entity_id())
                    }
                    _ => None,
                })
                .expect("a pane on the directory")
        })
    }

    /// An application that runs in a terminal opens in a terminal pane of
    /// its own, in the file's directory, which takes the keyboard.
    #[gpui::test]
    fn a_terminal_application_opens_in_a_terminal_pane(cx: &mut TestAppContext) {
        use crate::apps::{Choices, DesktopApp};
        let dir = Scratch::new("in-terminal");
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());
        // Prints nothing, so the terminal's reader never wakes the test.
        let app = DesktopApp::new(
            "wait.desktop",
            "Wait",
            "sh -c \"sleep 30\" sh %f",
            &["text/plain"],
        )
        .in_terminal();
        let choices = Choices {
            file_type: Some("text/plain".into()),
            for_type: vec![app],
            has_default: false,
            others: Vec::new(),
        };
        let from = pane_on(&workspace, &dir.path("a"), cx);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.offer_apps(dir.path("a/note"), from, choices, window, cx);
            });
        });
        let titles = cx.update(|_, cx| workspace.read(cx).palette.as_ref().unwrap().titles(cx));
        assert_eq!(titles, ["Wait (terminal)"]);
        cx.update(|window, cx| workspace.update(cx, |w, cx| w.run_palette(0, window, cx)));
        cx.run_until_parked();

        let terminal = cx.update(|window, cx| {
            workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .find_map(|panel| match panel {
                    super::super::panel::Panel::Terminal(terminal) => Some(terminal),
                    _ => None,
                })
                .map(|terminal| {
                    let terminal = terminal.read(cx);
                    (
                        terminal.focus.is_focused(window),
                        terminal.pane.read(cx).cwd(),
                        terminal.pane.read(cx).is_running(),
                    )
                })
        });
        let (focused, cwd, running) = terminal.expect("a terminal pane");
        assert!(focused, "it takes the keyboard");
        assert_eq!(cwd, Some(dir.path("a")));
        assert!(running);
        assert_eq!(notice(&workspace, cx), None);

        // One that is not there says so, and no pane opens for it.
        let missing =
            DesktopApp::new("x.desktop", "X", "termfiles-no-such-app %f", &[]).in_terminal();
        let choices = Choices {
            file_type: None,
            for_type: vec![missing],
            has_default: false,
            others: Vec::new(),
        };
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.offer_apps(dir.path("a/note"), from, choices, window, cx);
                workspace.run_palette(0, window, cx);
            });
        });
        cx.run_until_parked();
        let said = notice(&workspace, cx).expect("a notice");
        assert!(
            said.starts_with("cannot run termfiles-no-such-app"),
            "{said}"
        );
        let terminals = cx.update(|_, cx| {
            workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .filter(|pane| matches!(pane, super::super::panel::Panel::Terminal(_)))
                .count()
        });
        assert_eq!(terminals, 1);
    }

    /// Give the keyboard to the file pane on `dir`.
    fn focus_pane(workspace: &Entity<Workspace>, dir: &Path, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            let files = workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .find_map(|panel| match panel {
                    super::super::panel::Panel::Files(files) if files.read(cx).cwd(cx) == dir => {
                        Some(files)
                    }
                    _ => None,
                })
                .expect("a pane on the directory");
            let focus = files.read(cx).focus.clone();
            focus.focus(window, cx);
        });
        cx.run_until_parked();
    }

    /// The name under the cursor of the file pane on `dir`.
    fn cursor_in(
        workspace: &Entity<Workspace>,
        dir: &Path,
        cx: &mut VisualTestContext,
    ) -> Option<String> {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .find_map(|panel| match panel {
                    super::super::panel::Panel::Files(files) if files.read(cx).cwd(cx) == dir => {
                        Some(files)
                    }
                    _ => None,
                })
                .and_then(|files| {
                    files
                        .read(cx)
                        .pane
                        .read(cx)
                        .cursor_entry()
                        .map(|entry| entry.name.clone())
                })
        })
    }

    /// Ctrl+C in one pane and Ctrl+V in another copies; Ctrl+X moves, and
    /// only the once.
    #[gpui::test]
    fn copy_and_cut_paste_into_another_pane(cx: &mut TestAppContext) {
        let dir = Scratch::new("clipboard");
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());

        focus_pane(&workspace, &dir.path("a"), cx);
        cx.simulate_keystrokes("ctrl-c");
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied, Some(dir.path("a/note").display().to_string()));
        focus_pane(&workspace, &dir.path("b"), cx);
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(dir.path("b/note")).unwrap(), "hi");
        assert!(dir.path("a/note").exists(), "a copy leaves the original");

        // Pasting the same again is refused: the name is taken.
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        assert!(notice(&workspace, cx).unwrap().contains("already has note"));

        fs::remove_file(dir.path("b/note")).unwrap();
        focus_pane(&workspace, &dir.path("a"), cx);
        cx.simulate_keystrokes("ctrl-x");
        focus_pane(&workspace, &dir.path("b"), cx);
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        assert!(dir.path("b/note").exists());
        assert!(!dir.path("a/note").exists(), "a cut moves it");
        assert_eq!(listed(&workspace, &dir.path("b"), cx), ["sub", "note"]);
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        assert_eq!(notice(&workspace, cx).as_deref(), Some("nothing to paste"));
    }

    /// F2 asks a new name, starting from the old; Ctrl+N makes a file, or a
    /// folder for a name ending in `/`; the cursor goes to what was made.
    #[gpui::test]
    fn rename_and_create_ask_a_name_and_go_to_it(cx: &mut TestAppContext) {
        let dir = Scratch::new("names");
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());
        focus_pane(&workspace, &dir.path("a"), cx);

        cx.simulate_keystrokes("f2");
        let titles = cx.update(|_, cx| workspace.read(cx).palette.as_ref().unwrap().titles(cx));
        assert_eq!(titles, ["Rename to “note”"], "it starts from the old name");
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("renamed.txt");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(dir.path("a/renamed.txt").exists());
        assert!(!dir.path("a/note").exists());
        assert_eq!(
            cursor_in(&workspace, &dir.path("a"), cx).as_deref(),
            Some("renamed.txt")
        );

        cx.simulate_keystrokes("ctrl-n");
        cx.simulate_input("made/");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(dir.path("a/made").is_dir());
        assert_eq!(
            cursor_in(&workspace, &dir.path("a"), cx).as_deref(),
            Some("made")
        );
    }

    /// Shift+Delete asks first; only going ahead deletes.
    #[gpui::test]
    fn delete_for_good_asks_first(cx: &mut TestAppContext) {
        let dir = Scratch::new("delete");
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());
        focus_pane(&workspace, &dir.path("a"), cx);

        cx.simulate_keystrokes("shift-delete");
        let titles = cx.update(|_, cx| workspace.read(cx).palette.as_ref().unwrap().titles(cx));
        assert_eq!(titles[1], "Cancel");
        assert!(titles[0].starts_with("Delete note for good"), "{titles:?}");
        cx.update(|window, cx| workspace.update(cx, |w, cx| w.run_palette(1, window, cx)));
        cx.run_until_parked();
        assert!(dir.path("a/note").exists(), "cancelled");

        cx.simulate_keystrokes("shift-delete");
        cx.update(|window, cx| workspace.update(cx, |w, cx| w.run_palette(0, window, cx)));
        cx.run_until_parked();
        assert!(!dir.path("a/note").exists());
        assert_eq!(listed(&workspace, &dir.path("a"), cx), Vec::<String>::new());
    }

    #[gpui::test]
    fn a_drop_that_would_write_over_a_file_is_refused(cx: &mut TestAppContext) {
        let dir = Scratch::new("taken");
        fs::write(dir.path("b/note"), "old").unwrap();
        let (workspace, _, cx) = workspace_from(cx, &dir.layout());

        drag(
            format!("file-row {}", dir.path("a/note").display()),
            format!("files-header {}", dir.path("b").display()),
            Modifiers::none(),
            cx,
        );

        assert!(dir.path("a/note").exists());
        assert_eq!(fs::read_to_string(dir.path("b/note")).unwrap(), "old");
        assert!(
            notice(&workspace, cx).is_some_and(|text| text.contains("already has note")),
            "{:?}",
            notice(&workspace, cx)
        );
    }
}

mod watching {
    //! A file pane following its directory as it changes on disk.

    use super::layouts::workspace_from;
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};

    /// The one file pane of the workspace, its directory watched. Parking
    /// is allowed for the rest of the test, so the watcher's thread may
    /// wake the scheduler.
    fn watched_pane(
        workspace: &Entity<Workspace>,
        cx: &mut VisualTestContext,
    ) -> Entity<FilesPanel> {
        cx.executor().allow_parking();
        cx.update(|_window, cx| {
            let files = workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .find_map(|panel| match panel {
                    super::super::panel::Panel::Files(files) => Some(files),
                    _ => None,
                })
                .expect("a file pane");
            files.update(cx, |files, cx| files.start_watching(cx));
            files
        })
    }

    fn names(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> Vec<String> {
        cx.update(|_window, cx| {
            files
                .read(cx)
                .pane
                .read(cx)
                .entries()
                .iter()
                .map(|entry| entry.name.clone())
                .collect()
        })
    }

    /// Let real time pass, and the test clock with it, until the pane
    /// lists `want`; panics after a few seconds.
    fn wait_for(files: &Entity<FilesPanel>, want: &[&str], cx: &mut VisualTestContext) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            cx.run_until_parked();
            if names(files, cx) == want {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the pane listed {:?}, never {want:?}",
                names(files, cx)
            );
            std::thread::sleep(Duration::from_millis(20));
            cx.executor().advance_clock(Duration::from_millis(50));
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("termfiles-watch-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join("b")).unwrap();
        dir
    }

    fn layout(dir: &Path) -> String {
        format!(
            r#"
            version = 1
            [root]
            tabs = [{{ files = {{ dir = "{}" }} }}]
            "#,
            dir.display()
        )
    }

    #[gpui::test]
    fn a_file_made_and_removed_on_disk_comes_and_goes(cx: &mut TestAppContext) {
        let dir = scratch("made");
        let (workspace, _, cx) = workspace_from(cx, &layout(&dir.join("a")));
        let files = watched_pane(&workspace, cx);
        wait_for(&files, &[], cx);

        fs::write(dir.join("a/new"), "").unwrap();
        wait_for(&files, &["new"], cx);
        fs::rename(dir.join("a/new"), dir.join("a/renamed")).unwrap();
        wait_for(&files, &["renamed"], cx);
        fs::remove_file(dir.join("a/renamed")).unwrap();
        wait_for(&files, &[], cx);
        let _ = fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn a_directory_moved_away_shows_it_is_gone(cx: &mut TestAppContext) {
        let dir = scratch("gone");
        let (workspace, _, cx) = workspace_from(cx, &layout(&dir.join("a")));
        let files = watched_pane(&workspace, cx);
        wait_for(&files, &[], cx);

        fs::rename(dir.join("a"), dir.join("elsewhere")).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cx.update(|_window, cx| {
            matches!(
                files.read(cx).pane.read(cx).listing,
                termfiles_files::Listing::Error(_)
            )
        }) {
            assert!(
                Instant::now() < deadline,
                "the pane never showed its directory gone"
            );
            std::thread::sleep(Duration::from_millis(20));
            cx.executor().advance_clock(Duration::from_millis(50));
            cx.run_until_parked();
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn the_watch_follows_the_pane_to_another_directory(cx: &mut TestAppContext) {
        let dir = scratch("moved");
        let (workspace, _, cx) = workspace_from(cx, &layout(&dir.join("a")));
        let files = watched_pane(&workspace, cx);
        cx.update(|_window, cx| {
            files.update(cx, |files, cx| files.navigate_to(dir.join("b"), cx));
        });
        wait_for(&files, &[], cx);

        fs::write(dir.join("b/there"), "").unwrap();
        wait_for(&files, &["there"], cx);
        let _ = fs::remove_dir_all(&dir);
    }
}

mod palette_backdrop {
    //! The palette lies over the panes, which do not take the mouse while
    //! it is open.

    use super::layouts::workspace_from;
    use super::*;

    /// How far down the file pane's list has scrolled, in pixels.
    fn scrolled(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> f32 {
        cx.update(|_window, cx| {
            let files = workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .find_map(|panel| match panel {
                    super::super::panel::Panel::Files(files) => Some(files),
                    _ => None,
                })
                .expect("a file pane");
            let offset = files
                .read(cx)
                .pane
                .read(cx)
                .scroll
                .0
                .borrow()
                .base_handle
                .offset();
            -f32::from(offset.y)
        })
    }

    #[gpui::test]
    fn the_wheel_over_the_palette_does_not_scroll_the_pane_beneath(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("termfiles-backdrop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in 0..200 {
            std::fs::write(dir.join(format!("file-{n:03}")), "").unwrap();
        }
        let layout = format!(
            "version = 1\n[root]\ntabs = [{{ files = {{ dir = \"{}\" }} }}]\n",
            dir.display()
        );
        let (workspace, (_, height), cx) = workspace_from(cx, &layout);
        // Low on the left: over the list, and beside the palette, which is
        // narrower than the window and near its top.
        let at = gpui::point(px(20.0), px(height - 40.0));
        let wheel = |cx: &mut VisualTestContext| {
            cx.simulate_event(gpui::ScrollWheelEvent {
                position: at,
                delta: gpui::ScrollDelta::Lines(gpui::point(0.0, -10.0)),
                ..Default::default()
            });
            cx.run_until_parked();
        };

        cx.simulate_keystrokes("ctrl-shift-p");
        assert!(cx.update(|_, cx| workspace.read(cx).palette.is_some()));
        wheel(cx);
        assert_eq!(scrolled(&workspace, cx), 0.0, "the pane beneath kept still");

        cx.simulate_keystrokes("escape");
        assert!(cx.update(|_, cx| workspace.read(cx).palette.is_none()));
        wheel(cx);
        assert!(
            scrolled(&workspace, cx) > 0.0,
            "the same wheel scrolls it now"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

mod closing_focus {
    //! Where the keyboard goes when the group that had it closes: to the
    //! group that takes its space.

    use super::layouts::workspace_from;
    use super::*;
    use std::fs;
    use std::path::Path;

    /// A, B side by side above C, each a file pane on a directory of its
    /// name; the workspace, and the directories.
    fn three<'a>(
        cx: &'a mut TestAppContext,
        test: &str,
    ) -> (Entity<Workspace>, PathBuf, &'a mut VisualTestContext) {
        let dir =
            std::env::temp_dir().join(format!("termfiles-closing-{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for name in ["A", "B", "C"] {
            fs::create_dir_all(dir.join(name)).unwrap();
        }
        let pane = |name: &str| {
            format!(
                "{{ tabs = [{{ files = {{ dir = \"{}\" }} }}] }}",
                dir.join(name).display()
            )
        };
        let layout = format!(
            "version = 1\n[root]\nsplit = \"vertical\"\nchildren = [\n  {{ split = \"horizontal\", children = [{}, {}] }},\n  {},\n]\n",
            pane("A"),
            pane("B"),
            pane("C"),
        );
        let (workspace, _, cx) = workspace_from(cx, &layout);
        (workspace, dir, cx)
    }

    fn pane_on(
        workspace: &Entity<Workspace>,
        dir: &Path,
        cx: &mut VisualTestContext,
    ) -> Entity<FilesPanel> {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .find_map(|panel| match panel {
                    super::super::panel::Panel::Files(files) if files.read(cx).cwd(cx) == dir => {
                        Some(files)
                    }
                    _ => None,
                })
                .expect("a pane on the directory")
        })
    }

    /// Close the pane on `name`, having given it the keyboard; the name of
    /// the directory of the pane that has the keyboard after.
    fn close(
        workspace: &Entity<Workspace>,
        dir: &Path,
        name: &str,
        cx: &mut VisualTestContext,
    ) -> Option<String> {
        let pane = pane_on(workspace, &dir.join(name), cx);
        cx.update(|window, cx| {
            let focus = pane.read(cx).focus.clone();
            focus.focus(window, cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.remove_panel(pane.entity_id(), window, cx)
            });
        });
        cx.run_until_parked();
        cx.update(|window, cx| {
            workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .find_map(|panel| match panel {
                    super::super::panel::Panel::Files(files)
                        if files.read(cx).focus.is_focused(window) =>
                    {
                        files
                            .read(cx)
                            .cwd(cx)
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                    }
                    _ => None,
                })
        })
    }

    #[gpui::test]
    fn the_group_before_takes_the_keyboard_as_it_takes_the_space(cx: &mut TestAppContext) {
        let (workspace, dir, cx) = three(cx, "before");
        assert_eq!(close(&workspace, &dir, "B", cx).as_deref(), Some("A"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn a_first_group_hands_the_keyboard_to_the_one_after(cx: &mut TestAppContext) {
        let (workspace, dir, cx) = three(cx, "first");
        assert_eq!(close(&workspace, &dir, "A", cx).as_deref(), Some("B"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Below a split, the group nearest the gap: the last of the row above.
    #[gpui::test]
    fn the_nearest_group_of_a_split_takes_it(cx: &mut TestAppContext) {
        let (workspace, dir, cx) = three(cx, "split");
        assert_eq!(close(&workspace, &dir, "C", cx).as_deref(), Some("B"));
        let _ = fs::remove_dir_all(&dir);
    }
}
