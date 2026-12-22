//! A file log pane: a layout's `log = {}`, or Workspace: Open File Log
//! Pane, showing the log as it grows, an entry that did more opening with
//! a click; and saved again as `log = {}`.

use super::*;
use termfiles_ui::actions::workspace::NewFileLog;
use termfiles_ui::panels::file_log::pane::FileLogPanel;
use termfiles_ui::panels::file_log::{FileLog, Kind, Logged};
use termfiles_ui::panels::panel::Panel;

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
    assert!(cx.update(|_, cx| log.read(cx).is_open(1, cx)));
    cx.simulate_click(second.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| log.read(cx).is_open(1, cx)));

    // Saved as it was written.
    let root = cx
        .update(|_, cx| workspace.read(cx).layout_root(cx))
        .expect("a root");
    let termfiles_protocol::layout::Node::Split { children, .. } = root else {
        panic!("a split");
    };
    let termfiles_protocol::layout::Node::Tabs(group) = &children[1].1 else {
        panic!("a group");
    };
    assert_eq!(
        group.tabs[0].pane().expect("a pane").pane,
        termfiles_protocol::layout::Pane::FileLog
    );
}

#[gpui::test]
fn the_palette_command_opens_a_log_pane(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, WITH_LOG);
    assert_eq!(logs(&workspace, cx).len(), 1);
    cx.dispatch_action(NewFileLog);
    cx.run_until_parked();
    assert_eq!(logs(&workspace, cx).len(), 2, "another opened");
}

/// An entry that can be undone has an Undo, which undoes it; then it says
/// it is undone.
#[gpui::test]
fn an_entrys_undo_undoes_it(cx: &mut TestAppContext) {
    use termfiles_protocol::undo::{Undo, UndoStep};

    let dir = crate::scratch::TempDir::new("log-undo");
    let made = dir.join("made");
    std::fs::write(&made, "").unwrap();
    termfiles_files_core::use_trash_on_this_thread(Some(dir.join("trash")));
    let (_workspace, _, cx) = workspace_from(cx, WITH_LOG);
    cx.update(|_, cx| {
        let undo = Undo::default().then(UndoStep::Trash(vec![made.clone()]));
        FileLog::record_as(cx, Logged::new("Made made"), None, Some(undo), Kind::Done);
    });
    cx.run_until_parked();
    let button = cx.debug_bounds("log-undo-0").expect("its Undo drawn");
    cx.simulate_click(button.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(!made.exists(), "undone: to the trash");
    assert!(cx.update(|_, cx| FileLog::newest_first(cx)[1].undone));
    assert!(
        cx.debug_bounds("log-undo-0").is_none(),
        "no Undo once undone"
    );
    termfiles_files_core::use_trash_on_this_thread(None);
}
