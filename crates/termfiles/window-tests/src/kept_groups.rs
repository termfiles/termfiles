//! Tab groups a layout keep when their tabs have all closed, and the layout's
//! own key bindings that open a pane in a group it named.

use super::*;
use gpui::{Bounds, Pixels};
use gpui_kit::component::dock::PaneRef;
use std::borrow::Cow;
use termfiles_protocol::layout::{self, Layout};
use termfiles_ui::actions::workspace::NewTerminalIn;
use termfiles_ui::keymap::Binding;

/// The workspace `text` builds, with `cat` for the terminals it opens
/// later as well: a shell's prompt would arrive from the pty's reader
/// thread, which the test scheduler refuses.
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

/// A kept group "side" with one file pane, beside a terminal.
const SIDE: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { name = "side", keep = true, tabs = [{ files = { dir = "/" } }] },
      { tabs = [{ terminal = { shell = "@cat@" } }] },
    ]
"#;

/// What each tab group holds, in reading order: `files`, `terminal`, or
/// `empty` for a kept group's stand-in.
fn contents(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Vec<&'static str>> {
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
          { tabs = [{ terminal = { shell = "@cat@" } }] },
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
            .map(|node| workspace.dock_shared.bounds(node).expect("drawn"))
            .collect()
    });
    let close = cx.debug_bounds("title-close").expect("a tab drawn");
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
        termfiles_ui::keymap::install(&[row], cx).expect("the row loads");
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
    let text = layout::replace_root(layout::BUILTIN, &root, termfiles_ui::is_icon, home()).unwrap();
    assert_eq!(
        Layout::parse(&text, termfiles_ui::is_icon, home())
            .unwrap()
            .root,
        root,
        "{text}"
    );
}
