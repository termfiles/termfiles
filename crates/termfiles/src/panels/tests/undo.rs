//! Undoing from the file log: a copy's copies go to the trash, a move and
//! a rename move back, the trash gives back, what was made goes; an undo is
//! logged, not undone twice, and refused when the files have changed since.

use std::fs;
use std::path::Path;

use super::file_drops::{Scratch, focus_pane, notice};
use super::*;
use crate::panels::file_log::FileLog;
use crate::panels::file_ops::NameFor;
use crate::settings::{ConfirmSettings, Settings};

/// The window on `dir`'s `a` and `b`, trashing into `dir`'s `trash`, not
/// the user's, and asking nothing first.
fn open<'a>(
    cx: &'a mut TestAppContext,
    dir: &Scratch,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    termfiles_files::use_trash_on_this_thread(Some(dir.path("trash")));
    cx.update(|cx| {
        cx.set_global(Settings {
            confirm: ConfirmSettings {
                trash: false,
                ..Default::default()
            },
            ..Default::default()
        })
    });
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    (workspace, cx)
}

/// The newest entry's number.
fn newest(cx: &mut VisualTestContext) -> u64 {
    cx.update(|_, cx| FileLog::newest_first(cx)[0].seq)
}

fn undo(workspace: &Entity<Workspace>, seq: u64, cx: &mut VisualTestContext) {
    cx.update(|_, cx| workspace.update(cx, |workspace, cx| workspace.undo_logged(seq, cx)));
    cx.run_until_parked();
}

fn paste(
    workspace: &Entity<Workspace>,
    from: &Path,
    into: &Path,
    cut: bool,
    cx: &mut VisualTestContext,
) {
    focus_pane(workspace, from, cx);
    cx.simulate_keystrokes(if cut { "ctrl-x" } else { "ctrl-c" });
    focus_pane(workspace, into, cx);
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
}

#[gpui::test]
fn a_copy_is_undone_by_trashing_the_copy(cx: &mut TestAppContext) {
    let dir = Scratch::new("undo-copy");
    let (workspace, cx) = open(cx, &dir);
    paste(&workspace, &dir.path("a"), &dir.path("b"), false, cx);
    assert!(dir.path("b/note").exists());
    let copied = newest(cx);

    undo(&workspace, copied, cx);
    assert!(!dir.path("b/note").exists(), "the copy went");
    assert!(dir.path("a/note").exists(), "the original stayed");
    assert!(dir.path("trash/files/note").exists(), "to the trash");
    let (what, undone) = cx.update(|_, cx| {
        let log = FileLog::newest_first(cx);
        (log[0].logged.what.clone(), log[1].undone)
    });
    assert!(what.starts_with("Undid: Copied"), "{what}");
    assert!(undone, "the copy is marked undone");

    undo(&workspace, copied, cx);
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("undone already"), "{said}");
}

#[gpui::test]
fn a_move_moves_back(cx: &mut TestAppContext) {
    let dir = Scratch::new("undo-move");
    let (workspace, cx) = open(cx, &dir);
    paste(&workspace, &dir.path("a"), &dir.path("b"), true, cx);
    assert!(dir.path("b/note").exists() && !dir.path("a/note").exists());

    undo(&workspace, newest(cx), cx);
    assert_eq!(fs::read_to_string(dir.path("a/note")).unwrap(), "hi");
    assert!(!dir.path("b/note").exists());
}

#[gpui::test]
fn the_trash_gives_back(cx: &mut TestAppContext) {
    let dir = Scratch::new("undo-trash");
    let (workspace, cx) = open(cx, &dir);
    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("delete");
    cx.run_until_parked();
    assert!(!dir.path("a/note").exists(), "trashed");
    let trashed = newest(cx);

    // Something else there since: refused, nothing done.
    fs::write(dir.path("a/note"), "new").unwrap();
    undo(&workspace, trashed, cx);
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("cannot undo it"), "{said}");
    assert_eq!(fs::read_to_string(dir.path("a/note")).unwrap(), "new");

    fs::remove_file(dir.path("a/note")).unwrap();
    undo(&workspace, trashed, cx);
    assert_eq!(
        fs::read_to_string(dir.path("a/note")).unwrap(),
        "hi",
        "back"
    );
    assert!(!dir.path("trash/files/note").exists());
    assert!(!dir.path("trash/info/note.trashinfo").exists());
}

#[gpui::test]
fn a_rename_and_a_file_made_are_undone(cx: &mut TestAppContext) {
    let dir = Scratch::new("undo-names");
    let (workspace, cx) = open(cx, &dir);
    let files = files_on(&workspace, &dir.path("a"), cx);
    let panel = files.entity_id();
    let name = |what: NameFor, name: &str, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |w, cx| w.named(what, name.to_string(), window, cx))
        });
        cx.run_until_parked();
    };

    name(
        NameFor::Rename {
            panel,
            path: dir.path("a/note"),
        },
        "renamed",
        cx,
    );
    assert!(dir.path("a/renamed").exists());
    undo(&workspace, newest(cx), cx);
    assert!(dir.path("a/note").exists() && !dir.path("a/renamed").exists());

    name(
        NameFor::Create {
            panel,
            dir: dir.path("a"),
        },
        "made/",
        cx,
    );
    assert!(dir.path("a/made").is_dir());
    undo(&workspace, newest(cx), cx);
    assert!(!dir.path("a/made").exists(), "what was made went");
    assert!(dir.path("trash/files/made").is_dir());
}
