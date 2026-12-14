//! The file log: what a file pane did, done or failed, listed by
//! Workspace: Show File Log newest first, an entry chosen listing what it
//! did item by item.

use std::fs;

use super::file_drops::{Scratch, focus_pane, notice};
use super::*;
use termfiles_ui::actions::workspace::ShowFileLog;
use termfiles_ui::panels::file_ops::NameFor;

/// The rows the palette lists, if it is open.
fn palette_rows(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Vec<String>> {
    cx.update(|_, cx| Some(workspace.read(cx).palette.as_ref()?.titles(cx)))
}

fn show_log(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.dispatch_action(Box::new(ShowFileLog), cx));
    cx.run_until_parked();
}

#[gpui::test]
fn the_log_lists_what_was_done_newest_first(cx: &mut TestAppContext) {
    let dir = Scratch::new("file-log");
    fs::write(dir.path("a/two"), "2").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let shown = |rest: &str| termfiles_ui::panels::panel::home_relative(&dir.path(rest));

    focus_pane(&workspace, &dir.path("a"), cx);
    show_log(cx);
    assert_eq!(palette_rows(&workspace, cx), None);
    assert_eq!(
        notice(&workspace, cx).as_deref(),
        Some("No file operations yet")
    );

    // Two copied, one renamed, and a rename that fails.
    cx.simulate_keystrokes("ctrl-a ctrl-c");
    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    let files = files_on(&workspace, &dir.path("a"), cx);
    let panel = files.entity_id();
    for name in ["renamed", "no/good"] {
        let path = dir.path(if name == "renamed" { "a/note" } else { "a/two" });
        cx.update(|window, cx| {
            workspace.update(cx, |w, cx| {
                w.named(
                    NameFor::Rename { panel, path },
                    name.to_string(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
    }
    assert!(dir.path("a/renamed").exists());

    show_log(cx);
    let rows = palette_rows(&workspace, cx).expect("the log");
    assert_eq!(rows.len(), 3, "{rows:#?}");
    let time = |row: &str| {
        let (time, _) = row.split_once("  ").unwrap();
        time.len() == 8 && time.as_bytes()[2] == b':' && time.as_bytes()[5] == b':'
    };
    assert!(rows.iter().all(|row| time(row)), "{rows:#?}");
    assert!(
        rows[0].ends_with(&format!(
            "✗ Renamed {} to no/good — “no/good” is not a name",
            shown("a/two")
        )),
        "{}",
        rows[0]
    );
    assert!(
        rows[1].ends_with(&format!("Renamed {} to renamed", shown("a/note"))),
        "{}",
        rows[1]
    );
    assert!(
        rows[2].ends_with(&format!("Copied 2 items into {}", shown("b"))),
        "{}",
        rows[2]
    );

    // The copy, item by item.
    cx.update(|window, cx| workspace.update(cx, |w, cx| w.run_palette(2, window, cx)));
    cx.run_until_parked();
    let details = palette_rows(&workspace, cx).expect("its details");
    assert_eq!(details[0], rows[2]);
    let mut items = details[1..].to_vec();
    items.sort();
    assert_eq!(
        items,
        [
            format!("    {} → {}", shown("a/note"), shown("b/note")),
            format!("    {} → {}", shown("a/two"), shown("b/two")),
        ]
    );
}
