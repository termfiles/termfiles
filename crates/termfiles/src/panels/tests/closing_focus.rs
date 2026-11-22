//! Where the keyboard goes when the group that had it closes: to the
//! group that takes its space.

use super::*;
use std::fs;

/// A, B side by side above C, each a file pane on a directory of its
/// name; the workspace, and the directories.
fn three<'a>(
    cx: &'a mut TestAppContext,
    test: &str,
) -> (Entity<Workspace>, TempDir, &'a mut VisualTestContext) {
    let dir = TempDir::new(&format!("closing-{test}"));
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

/// Close the pane on `name`, having given it the keyboard; the name of
/// the directory of the pane that has the keyboard after.
fn close(
    workspace: &Entity<Workspace>,
    dir: &TempDir,
    name: &str,
    cx: &mut VisualTestContext,
) -> Option<String> {
    let pane = files_on(workspace, &dir.join(name), cx);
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
    let panels = file_panels(workspace, cx);
    cx.update(|window, cx| {
        panels
            .iter()
            .find(|files| files.read(cx).focus.is_focused(window))
            .and_then(|files| {
                let cwd = files.read(cx).cwd(cx);
                cwd.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
    })
}

#[gpui::test]
fn the_group_before_takes_the_keyboard_as_it_takes_the_space(cx: &mut TestAppContext) {
    let (workspace, dir, cx) = three(cx, "before");
    assert_eq!(close(&workspace, &dir, "B", cx).as_deref(), Some("A"));
}

#[gpui::test]
fn a_first_group_hands_the_keyboard_to_the_one_after(cx: &mut TestAppContext) {
    let (workspace, dir, cx) = three(cx, "first");
    assert_eq!(close(&workspace, &dir, "A", cx).as_deref(), Some("B"));
}

/// Below a split, the group nearest the gap: the last of the row above.
#[gpui::test]
fn the_nearest_group_of_a_split_takes_it(cx: &mut TestAppContext) {
    let (workspace, dir, cx) = three(cx, "split");
    assert_eq!(close(&workspace, &dir, "C", cx).as_deref(), Some("B"));
}
