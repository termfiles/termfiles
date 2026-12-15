//! Undoing from the file log: a copy's copies go to the trash, a move and
//! a rename move back, the trash gives back, what was made goes; an undo is
//! logged, not undone twice, and refused when the files have changed since.

use std::fs;
use std::path::Path;

use super::file_drops::{Scratch, focus_pane, notice};
use super::*;
use termfiles_ui::panels::file_log::FileLog;
use termfiles_ui::panels::file_ops::NameFor;
use termfiles_ui::settings::{ConfirmSettings, Settings};

/// The window on `dir`'s `a` and `b`, trashing into `dir`'s `trash`, not
/// the user's, and asking nothing first.
fn open<'a>(
    cx: &'a mut TestAppContext,
    dir: &Scratch,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    open_with(cx, dir, false)
}

/// [`open`], with vim's keys if `vim`.
fn open_with<'a>(
    cx: &'a mut TestAppContext,
    dir: &Scratch,
    vim: bool,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    termfiles_files_core::use_trash_on_this_thread(Some(dir.path("trash")));
    cx.update(|cx| {
        let mut settings = Settings {
            confirm: ConfirmSettings {
                trash: false,
                ..Default::default()
            },
            ..Default::default()
        };
        settings.files.vim_keys = vim;
        termfiles_ui::settings::install(cx, settings)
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

/// Ctrl+Z in a file pane undoes the newest operation not undone yet, and
/// again the one before it; with none left, it reports that.
#[gpui::test]
fn ctrl_z_undoes_the_newest_and_then_the_one_before(cx: &mut TestAppContext) {
    let dir = Scratch::new("undo-last");
    let (workspace, cx) = open(cx, &dir);
    paste(&workspace, &dir.path("a"), &dir.path("b"), false, cx);
    let files = files_on(&workspace, &dir.path("b"), cx);
    let panel = files.entity_id();
    cx.update(|window, cx| {
        workspace.update(cx, |w, cx| {
            w.named(
                NameFor::Rename {
                    panel,
                    path: dir.path("b/note"),
                },
                "renamed".to_string(),
                window,
                cx,
            )
        })
    });
    cx.run_until_parked();
    assert!(dir.path("b/renamed").exists());

    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    assert!(
        dir.path("b/note").exists() && !dir.path("b/renamed").exists(),
        "the rename first"
    );

    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    assert!(!dir.path("b/note").exists(), "then the copy");

    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("no file operation to undo"), "{said}");
}

/// With vim's keys, `u` undoes as Ctrl+Z does.
#[gpui::test]
fn u_undoes_with_vims_keys(cx: &mut TestAppContext) {
    let dir = Scratch::new("undo-vim");
    let (workspace, cx) = open_with(cx, &dir, true);
    paste(&workspace, &dir.path("a"), &dir.path("b"), false, cx);
    assert!(dir.path("b/note").exists());
    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("u");
    cx.run_until_parked();
    assert!(!dir.path("b/note").exists(), "the copy undone");
}

/// Ctrl+Shift+Z redoes what Ctrl+Z undid, and that is undone again as an
/// operation is; an operation done after an undo ends the redo.
#[gpui::test]
fn ctrl_shift_z_redoes_an_undo(cx: &mut TestAppContext) {
    let dir = Scratch::new("redo");
    let (workspace, cx) = open(cx, &dir);
    paste(&workspace, &dir.path("a"), &dir.path("b"), true, cx);
    assert!(dir.path("b/note").exists(), "moved");
    focus_pane(&workspace, &dir.path("b"), cx);
    let key = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };

    key("ctrl-z", cx);
    assert!(
        dir.path("a/note").exists() && !dir.path("b/note").exists(),
        "moved back"
    );
    key("ctrl-shift-z", cx);
    assert!(
        dir.path("b/note").exists() && !dir.path("a/note").exists(),
        "moved again"
    );
    let what = cx.update(|_, cx| FileLog::newest_first(cx)[0].logged.what.clone());
    assert!(what.starts_with("Redid: Moved"), "{what}");

    key("ctrl-shift-z", cx);
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("no undo to redo"), "redone once: {said}");

    // The redo undone again, as an operation is, and redone again.
    key("ctrl-z", cx);
    assert!(dir.path("a/note").exists(), "back again");
    let what = cx.update(|_, cx| FileLog::newest_first(cx)[0].logged.what.clone());
    assert!(what.starts_with("Undid: Moved"), "said of the move: {what}");
    key("ctrl-shift-z", cx);
    assert!(dir.path("b/note").exists(), "and forward again");

    // Undone, then something else done: nothing to redo.
    key("ctrl-z", cx);
    assert!(dir.path("a/note").exists());
    let files = files_on(&workspace, &dir.path("b"), cx);
    let panel = files.entity_id();
    cx.update(|window, cx| {
        workspace.update(cx, |w, cx| {
            w.named(
                NameFor::Create {
                    panel,
                    dir: dir.path("b"),
                },
                "new".to_string(),
                window,
                cx,
            )
        })
    });
    cx.run_until_parked();
    key("ctrl-shift-z", cx);
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("no undo to redo"), "{said}");
    assert!(dir.path("a/note").exists(), "the undo stays");
}

/// A trash undone and redone goes to the trash again, and comes back again.
#[gpui::test]
fn a_trash_is_redone_and_undone_again(cx: &mut TestAppContext) {
    let dir = Scratch::new("redo-trash");
    let (workspace, cx) = open(cx, &dir);
    focus_pane(&workspace, &dir.path("a"), cx);
    let key = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };
    key("delete", cx);
    assert!(!dir.path("a/note").exists());
    key("ctrl-z", cx);
    assert!(dir.path("a/note").exists(), "back");
    key("ctrl-shift-z", cx);
    assert!(!dir.path("a/note").exists(), "trashed again");
    key("ctrl-z", cx);
    assert_eq!(
        fs::read_to_string(dir.path("a/note")).unwrap(),
        "hi",
        "back again"
    );
}

/// Two undone, two redone: both come back, newest undo first, as in an
/// editor.
#[gpui::test]
fn two_undos_are_both_redone(cx: &mut TestAppContext) {
    let dir = Scratch::new("redo-two");
    let (workspace, cx) = open(cx, &dir);
    let files = files_on(&workspace, &dir.path("a"), cx);
    let panel = files.entity_id();
    for name in ["x", "y"] {
        cx.update(|window, cx| {
            workspace.update(cx, |w, cx| {
                w.named(
                    NameFor::Create {
                        panel,
                        dir: dir.path("a"),
                    },
                    name.to_string(),
                    window,
                    cx,
                )
            })
        });
        cx.run_until_parked();
    }
    focus_pane(&workspace, &dir.path("a"), cx);
    let key = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };
    key("ctrl-z", cx);
    key("ctrl-z", cx);
    assert!(!dir.path("a/x").exists() && !dir.path("a/y").exists());
    key("ctrl-shift-z", cx);
    assert!(
        dir.path("a/x").exists() && !dir.path("a/y").exists(),
        "x first"
    );
    key("ctrl-shift-z", cx);
    assert!(dir.path("a/y").exists(), "then y");
    key("ctrl-shift-z", cx);
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("no undo to redo"), "{said}");
}

/// Put something in `at` that cannot be copied: a socket, left with nobody
/// listening.
fn uncopyable(at: &Path) {
    std::os::unix::net::UnixListener::bind(at).unwrap();
}

/// Copy all of `a` into `b`.
fn paste_all(workspace: &Entity<Workspace>, dir: &Scratch, cx: &mut VisualTestContext) {
    focus_pane(workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("ctrl-a ctrl-c");
    focus_pane(workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
}

/// An operation that fails partway is undone for the part it did.
#[gpui::test]
fn a_copy_that_fails_partway_is_undone_for_what_it_copied(cx: &mut TestAppContext) {
    let dir = Scratch::new("undo-partway");
    uncopyable(&dir.path("a/zz"));
    let (workspace, cx) = open(cx, &dir);
    paste_all(&workspace, &dir, cx);
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("zz"), "why it failed: {said}");
    assert!(dir.path("b/note").exists(), "the one before it was copied");

    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    assert!(!dir.path("b/note").exists(), "and goes");
    assert!(dir.path("trash/files/note").exists(), "to the trash");
    assert!(dir.path("a/note").exists());
}

/// What was put in the trash to make room for something comes back when
/// that fails.
#[gpui::test]
fn what_was_to_be_replaced_comes_back_when_the_copy_fails(cx: &mut TestAppContext) {
    use super::name_taken::{answer, asking};
    use termfiles_ui::panels::name_taken::Answer;

    let dir = Scratch::new("undo-replace");
    fs::remove_file(dir.path("a/note")).unwrap();
    uncopyable(&dir.path("a/zz"));
    fs::write(dir.path("b/zz"), "mine").unwrap();
    let (workspace, cx) = open(cx, &dir);
    paste_all(&workspace, &dir, cx);
    let asked = asking(&workspace, cx).expect("the name is taken");
    answer(&asked, Answer::Replace, cx);
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("zz"), "why it failed: {said}");
    assert_eq!(
        fs::read_to_string(dir.path("b/zz")).ok().as_deref(),
        Some("mine"),
        "put back"
    );
    assert!(!dir.path("trash/files/zz").exists());
}
