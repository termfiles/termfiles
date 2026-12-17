//! Tab groups hidden and shown again by name: where the space goes, where
//! focus goes, and what a layout says of it.

use super::*;
use gpui::{Bounds, Pixels};
use termfiles_protocol::layout::{self, Layout};
use termfiles_ui::actions::workspace::{NewTerminalIn, ToggleGroup};

/// A file pane, beside a terminal in a group named "side" taking 30%.
const SIDE: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { tabs = [{ files = { dir = "/" } }] },
      { size = "30%", name = "side", tabs = [{ terminal = { shell = "@cat@" } }] },
    ]
"#;

fn workspace<'a>(
    cx: &'a mut TestAppContext,
    text: &str,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        termfiles_ui::settings::install(
            cx,
            termfiles_ui::settings::Settings {
                terminal: termfiles_ui::settings::TerminalSettings {
                    shell: Some(crate::test_programs::CAT.into()),
                    ..Default::default()
                },
                ..Default::default()
            },
        )
    });
    let (workspace, _, cx) = workspace_from(cx, text);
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
            .filter_map(|node| workspace.dock_shared.bounds(node))
            .collect()
    })
}

fn toggle(cx: &mut VisualTestContext) {
    cx.dispatch_action(ToggleGroup {
        group: "side".into(),
    });
    cx.run_until_parked();
}

fn focus_of(workspace: &Entity<Workspace>, ix: usize, cx: &mut VisualTestContext) -> FocusHandle {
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

/// Hiding the group that has focus moves it back to the pane that
/// had it before; showing a group gives it focus.
#[gpui::test]
fn focus_goes_back_where_it_was(cx: &mut TestAppContext) {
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
    let text = layout::replace_root(layout::BUILTIN, &root, termfiles_ui::is_icon, home()).unwrap();
    assert_eq!(
        Layout::parse(&text, termfiles_ui::is_icon, home())
            .unwrap()
            .root,
        root,
        "{text}"
    );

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
      { size = "30%", name = "side", keep = true, hide-empty = true, tabs = [{ terminal = { shell = "@cat@" } }] },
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

/// Its last tab closed, the group hides, focus going back to the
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
    assert!(has_focus(&files, cx), "focus is not given to a hidden pane");
    toggle(cx);
    assert_eq!(drawn(&workspace, cx).len(), 2);
}

/// One that starts empty starts hidden, and is saved so.
#[gpui::test]
fn an_empty_group_starts_hidden(cx: &mut TestAppContext) {
    let text = HIDE_EMPTY.replace(
        r#"tabs = [{ terminal = { shell = "@cat@" } }]"#,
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
        r#"tabs = [{ terminal = { shell = "@cat@" } }]"#,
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
    cx.dispatch_action(termfiles_ui::actions::workspace::NewFiles);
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
    let close = cx.debug_bounds("title-close").expect("a tab drawn");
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
        r#"tabs = [{ terminal = { shell = "@cat@" } }]"#,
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

/// An unkept group that loses its last tab is removed, and reports it.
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
        r#"tabs = [{ terminal = { shell = "@cat@" } }]"#,
        "tabs = []",
    );
    let (workspace, cx) = workspace(cx, &text);
    cx.update(|_window, cx| {
        let group = || Some(toml::from_str("group = \"side\"").unwrap());
        let step = |action: &str| termfiles_ui::keymap::StepRow {
            action: action.into(),
            args: group(),
            context: None,
        };
        let rows = [
            termfiles_ui::keymap::Binding {
                keys: "ctrl-alt-t".into(),
                action: "".into(),
                context: "Workspace && side.empty".into(),
                args: None,
                steps: vec![
                    step("workspace::NewTerminalIn"),
                    step("workspace::ToggleGroup"),
                ],
            },
            termfiles_ui::keymap::Binding {
                keys: "ctrl-alt-t".into(),
                action: "workspace::ToggleGroup".into(),
                context: "Workspace && !side.empty".into(),
                args: group(),
                steps: Vec::new(),
            },
        ];
        termfiles_ui::keymap::install(&rows, cx).expect("the rows load");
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
        let row = termfiles_ui::keymap::Binding {
            keys: "ctrl-alt-t".into(),
            action: "".into(),
            context: "Workspace".into(),
            args: None,
            steps: vec![
                termfiles_ui::keymap::StepRow {
                    action: "workspace::NewTerminalIn".into(),
                    args: group(),
                    context: None,
                },
                termfiles_ui::keymap::StepRow {
                    action: "workspace::ToggleGroup".into(),
                    args: group(),
                    context: Some("Workspace && side.hidden".into()),
                },
            ],
        };
        termfiles_ui::keymap::install(&[row], cx).expect("the row loads");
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
