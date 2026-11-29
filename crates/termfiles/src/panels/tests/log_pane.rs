//! A file log pane: a layout's `log = {}`, or Workspace: Open File Log
//! Pane, showing the log as it grows, an entry that did more opening with
//! a click; and saved again as `log = {}`.

use super::*;
use crate::actions::workspace::NewFileLog;
use crate::panels::file_log::{FileLog, Logged};
use crate::panels::log_pane::FileLogPanel;
use crate::panels::panel::Panel;

/// A terminal beside a file log.
const WITH_LOG: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { tabs = [{ terminal = { shell = "@cat@" } }] },
      { tabs = [{ log = {} }] },
    ]
"#;

/// The file log panes open.
fn logs(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Entity<FileLogPanel>> {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .all_panels(cx)
            .into_iter()
            .filter_map(|panel| match panel {
                Panel::FileLog(log) => Some(log),
                _ => None,
            })
            .collect()
    })
}

#[gpui::test]
fn a_log_pane_shows_what_is_done_as_it_is_done(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, WITH_LOG);
    let [log] = &logs(&workspace, cx)[..] else {
        panic!("one log pane");
    };
    assert!(cx.debug_bounds("log-entry-0").is_none(), "nothing yet");

    cx.update(|_, cx| {
        FileLog::record(cx, Logged::new("Made note"), None);
        FileLog::record(
            cx,
            Logged::new("Copied 2 items into ~/b")
                .with_details(vec!["~/a/one → ~/b/one".into(), "~/a/two → ~/b/two".into()]),
            None,
        );
    });
    cx.run_until_parked();
    let first = cx.debug_bounds("log-entry-0").expect("the first drawn");
    let second = cx.debug_bounds("log-entry-1").expect("the second drawn");
    assert!(second.top() < first.top(), "newest first");

    // The copy lists its items once clicked, and not after another click.
    cx.simulate_click(second.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(cx.update(|_, cx| log.read(cx).is_open(1)));
    cx.simulate_click(second.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| log.read(cx).is_open(1)));

    // Saved as it was written.
    let root = cx
        .update(|_, cx| workspace.read(cx).layout_root(cx))
        .expect("a root");
    let crate::layout::Node::Split { children, .. } = root else {
        panic!("a split");
    };
    let crate::layout::Node::Tabs(group) = &children[1].1 else {
        panic!("a group");
    };
    assert_eq!(group.tabs[0].pane, crate::layout::Pane::FileLog);
}

#[gpui::test]
fn the_palette_command_opens_a_log_pane(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, WITH_LOG);
    assert_eq!(logs(&workspace, cx).len(), 1);
    cx.dispatch_action(NewFileLog);
    cx.run_until_parked();
    assert_eq!(logs(&workspace, cx).len(), 2, "another opened");
}
