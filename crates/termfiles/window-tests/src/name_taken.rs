//! `[name-taken]`: a copy, a rename or making a file whose name is taken
//! where it would land asks a new one (changeable), puts the one there in
//! the trash, or leaves it out; or does so unasked; or refuses. Compressing
//! and extracting are in [`super::compressing`].

use std::fs;

use super::file_drops::{Scratch, focus_pane, notice};
use super::*;
use termfiles_files_protocol::Transfer;
use termfiles_ui::panels::file_ops::NameFor;
use termfiles_ui::panels::modal::Modal;
use termfiles_ui::panels::name_taken::{Answer, NameTakenDialog};
use termfiles_ui::settings::{NameTakenSettings, Settings, WhenTaken};

/// The workspace `scratch` lays out, with `then` (and `pattern`, if given)
/// for `[name-taken]`.
pub fn with_taken<'a>(
    cx: &'a mut TestAppContext,
    scratch: &Scratch,
    then: WhenTaken,
    pattern: Option<&str>,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let new_name = pattern.map_or_else(Default::default, |pattern| {
        termfiles_protocol::new_names::NamePattern::parse(pattern).unwrap()
    });
    cx.update(|cx| {
        termfiles_ui::settings::install(
            cx,
            Settings {
                name_taken: NameTakenSettings { then, new_name },
                ..Default::default()
            },
        )
    });
    let (workspace, _, cx) = workspace_from(cx, &scratch.layout());
    (workspace, cx)
}

/// The dialog asking about a taken name, while it is open.
pub fn asking(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<NameTakenDialog>> {
    cx.update(|_, cx| workspace.read(cx).modals.open_as())
}

/// The name the dialog offers, in its field.
pub fn offered(dialog: &Entity<NameTakenDialog>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| dialog.read(cx).name_value(cx))
}

/// Answer the dialog; a new name as if typed in its field.
pub fn answer(dialog: &Entity<NameTakenDialog>, answer: Answer, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| match answer {
            Answer::Rename(name) => {
                dialog.type_name(&name, window, cx);
                dialog.submit(window, cx);
            }
            answer => dialog.answer(answer, window, cx),
        })
    });
    cx.run_until_parked();
}

/// Cancel the dialog, as Escape does.
pub fn cancel<M: Modal>(modal: &Entity<M>, cx: &mut VisualTestContext) {
    cx.update(|_, cx| modal.update(cx, |modal, cx| modal.cancel(cx)));
    cx.run_until_parked();
}

/// Copy what is selected (or under the cursor) in the pane on `from` and
/// paste it in the pane on `into`.
fn copy_paste(
    workspace: &Entity<Workspace>,
    from: &Path,
    into: &Path,
    all: bool,
    cx: &mut VisualTestContext,
) {
    focus_pane(workspace, from, cx);
    if all {
        cx.simulate_keystrokes("ctrl-a");
    }
    cx.simulate_keystrokes("ctrl-c");
    focus_pane(workspace, into, cx);
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// Asked, the offered name can be taken as it is or changed; a name taken
/// too is said, and the dialog stays; Cancel does nothing at all.
#[gpui::test]
fn asking_offers_a_new_name_that_can_be_changed(cx: &mut TestAppContext) {
    let dir = Scratch::new("taken-ask");
    fs::write(dir.path("b/note"), "old").unwrap();
    let (workspace, cx) = with_taken(cx, &dir, WhenTaken::Ask, None);
    let (a, b) = (dir.path("a"), dir.path("b"));

    copy_paste(&workspace, &a, &b, false, cx);
    let asked = asking(&workspace, cx).expect("asked");
    assert_eq!(
        cx.update(|_, cx| asked.read(cx).asked_about().to_string()),
        "note"
    );
    assert_eq!(offered(&asked, cx), "note (2)");
    answer(&asked, Answer::Rename("note (2)".into()), cx);
    assert!(asking(&workspace, cx).is_none(), "closed");
    assert_eq!(read(dir.path("b/note (2)")), "hi");
    assert_eq!(read(dir.path("b/note")), "old", "not written over");

    copy_paste(&workspace, &a, &b, false, cx);
    let asked = asking(&workspace, cx).expect("asked again");
    assert_eq!(offered(&asked, cx), "note (3)", "the next free number");
    answer(&asked, Answer::Rename("note".into()), cx);
    let problem = cx.update(|_, cx| asked.read(cx).problem().map(str::to_string));
    assert!(problem.is_some_and(|problem| problem.contains("taken too")));
    assert!(asking(&workspace, cx).is_some(), "still open");
    answer(&asked, Answer::Rename("kept".into()), cx);
    assert_eq!(read(dir.path("b/kept")), "hi");

    copy_paste(&workspace, &a, &b, false, cx);
    let asked = asking(&workspace, cx).expect("asked");
    cancel(&asked, cx);
    assert!(asking(&workspace, cx).is_none());
    assert!(!dir.path("b/note (3)").exists(), "cancelled");
}

/// Replace puts the one there in the trash and takes its place; what is
/// copied cannot replace itself, beside its original, so there it is a
/// new name: a duplicate.
#[gpui::test]
fn replace_takes_the_place_of_the_one_there(cx: &mut TestAppContext) {
    let dir = Scratch::new("taken-replace");
    fs::write(dir.path("b/note"), "old").unwrap();
    let (workspace, cx) = with_taken(cx, &dir, WhenTaken::Ask, None);
    let (a, b) = (dir.path("a"), dir.path("b"));

    // Not the user's trash.
    termfiles_files_core::use_trash_on_this_thread(Some(dir.path("trash")));
    copy_paste(&workspace, &a, &b, false, cx);
    answer(&asking(&workspace, cx).unwrap(), Answer::Replace, cx);
    termfiles_files_core::use_trash_on_this_thread(None);
    let said = notice(&workspace, cx);
    assert_eq!(read(dir.path("b/note")), "hi", "replaced: {said:?}");
    assert_eq!(
        read(dir.path("trash/files/note")),
        "old",
        "the old one trashed"
    );
    assert!(!dir.path("b/note (2)").exists());

    copy_paste(&workspace, &a, &a, false, cx);
    let asked = asking(&workspace, cx).expect("its own name is taken by itself");
    answer(&asked, Answer::Replace, cx);
    assert!(asking(&workspace, cx).is_some(), "it cannot replace itself");
    answer(&asked, Answer::Rename("note (2)".into()), cx);
    assert_eq!(read(dir.path("a/note (2)")), "hi");
    assert_eq!(read(dir.path("a/note")), "hi");
}

/// Several taken: each is asked in turn, or one answer goes for the rest;
/// the ones left out are said, and the rest done.
#[gpui::test]
fn one_answer_can_go_for_the_rest(cx: &mut TestAppContext) {
    let dir = Scratch::new("taken-rest");
    fs::write(dir.path("a/two"), "2").unwrap();
    fs::write(dir.path("a/three"), "3").unwrap();
    fs::write(dir.path("b/note"), "old").unwrap();
    fs::write(dir.path("b/two"), "old").unwrap();
    let (workspace, cx) = with_taken(cx, &dir, WhenTaken::Ask, None);
    let (a, b) = (dir.path("a"), dir.path("b"));

    copy_paste(&workspace, &a, &b, true, cx);
    let asked = asking(&workspace, cx).expect("asked");
    assert_eq!(read(dir.path("b/three")), "", "nothing done while it asks");
    cx.update(|_, cx| asked.update(cx, |dialog, cx| dialog.set_for_rest(true, cx)));
    answer(&asked, Answer::Skip, cx);
    assert!(asking(&workspace, cx).is_none(), "both answered");
    assert_eq!(read(dir.path("b/three")), "3", "the free one done");
    assert_eq!(read(dir.path("b/note")), "old");
    assert_eq!(read(dir.path("b/two")), "old");
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("Left out 2"), "{said}");

    copy_paste(&workspace, &a, &b, true, cx);
    let asked = asking(&workspace, cx).expect("asked");
    cx.update(|_, cx| asked.update(cx, |dialog, cx| dialog.set_for_rest(true, cx)));
    answer(&asked, Answer::Rename("note (2)".into()), cx);
    assert!(asking(&workspace, cx).is_none());
    for (name, text) in [("note (2)", "hi"), ("two (2)", "2"), ("three (2)", "3")] {
        assert_eq!(read(dir.path(&format!("b/{name}"))), text, "{name}");
    }
}

/// `rename` names unasked, by the pattern.
#[gpui::test]
fn renaming_unasked_by_the_pattern(cx: &mut TestAppContext) {
    let dir = Scratch::new("taken-rename");
    let (workspace, cx) = with_taken(
        cx,
        &dir,
        WhenTaken::Rename,
        Some("{name}-{number}{extension}"),
    );
    let a = dir.path("a");
    copy_paste(&workspace, &a, &a, false, cx);
    assert!(asking(&workspace, cx).is_none(), "unasked");
    assert_eq!(read(dir.path("a/note-2")), "hi");
}

/// `skip` leaves the taken out, does the rest, and reports it.
#[gpui::test]
fn skipping_unasked(cx: &mut TestAppContext) {
    let dir = Scratch::new("taken-skip");
    fs::write(dir.path("a/two"), "2").unwrap();
    fs::write(dir.path("b/note"), "old").unwrap();
    let (workspace, cx) = with_taken(cx, &dir, WhenTaken::Skip, None);
    copy_paste(&workspace, &dir.path("a"), &dir.path("b"), true, cx);
    assert!(asking(&workspace, cx).is_none());
    assert_eq!(read(dir.path("b/note")), "old");
    assert_eq!(read(dir.path("b/two")), "2");
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.starts_with("Left out note"), "{said}");
}

/// `refuse` does nothing at all, and says why.
#[gpui::test]
fn refusing(cx: &mut TestAppContext) {
    let dir = Scratch::new("taken-refuse");
    fs::write(dir.path("a/two"), "2").unwrap();
    fs::write(dir.path("b/note"), "old").unwrap();
    let (workspace, cx) = with_taken(cx, &dir, WhenTaken::Refuse, None);
    copy_paste(&workspace, &dir.path("a"), &dir.path("b"), true, cx);
    assert!(asking(&workspace, cx).is_none());
    assert!(!dir.path("b/two").exists(), "nothing at all");
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(
        said.contains("already has note; nothing was copied"),
        "{said}"
    );
}

/// A rename onto a taken name, and making a name that is there, ask too;
/// the cursor goes to what was named.
#[gpui::test]
fn rename_and_make_ask_too(cx: &mut TestAppContext) {
    let dir = Scratch::new("taken-names");
    fs::write(dir.path("a/other.txt"), "other").unwrap();
    let (workspace, cx) = with_taken(cx, &dir, WhenTaken::Ask, None);
    let files = files_on(&workspace, &dir.path("a"), cx);
    let panel = files.entity_id();
    let name = |what: NameFor, name: &str, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |w, cx| w.named(what, name.to_string(), window, cx))
        });
        cx.run_until_parked();
    };
    let cursor = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let pane = files.read(cx).pane.read(cx).state();
            pane.cursor_entry().map(|entry| entry.name.clone())
        })
    };

    let path = dir.path("a/note");
    name(NameFor::Rename { panel, path }, "other.txt", cx);
    let asked = asking(&workspace, cx).expect("asked");
    assert_eq!(offered(&asked, cx), "other (2).txt");
    answer(&asked, Answer::Rename("other (2).txt".into()), cx);
    assert_eq!(read(dir.path("a/other (2).txt")), "hi");
    assert_eq!(read(dir.path("a/other.txt")), "other");
    assert_eq!(cursor(cx).as_deref(), Some("other (2).txt"));

    let dir_a = dir.path("a");
    name(NameFor::Create { panel, dir: dir_a }, "other.txt", cx);
    let asked = asking(&workspace, cx).expect("asked");
    answer(&asked, Answer::Rename("made.txt".into()), cx);
    assert!(dir.path("a/made.txt").is_file());
    assert_eq!(read(dir.path("a/other.txt")), "other");
    assert_eq!(cursor(cx).as_deref(), Some("made.txt"));
}

/// A second paste whose names are taken, while the first is being asked
/// about, is asked about after it, with the names as they are by then.
#[gpui::test]
fn two_pastes_are_asked_about_one_after_the_other(cx: &mut TestAppContext) {
    let dir = Scratch::new("taken-two");
    fs::write(dir.path("b/note"), "old").unwrap();
    let (workspace, cx) = with_taken(cx, &dir, WhenTaken::Ask, None);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            for _ in 0..2 {
                let (from, into) = (vec![dir.path("a/note")], dir.path("b"));
                workspace.run_transfer(from, into, Transfer::Copy, window, cx);
            }
        })
    });
    cx.run_until_parked();
    let asked = asking(&workspace, cx).expect("the first");
    answer(&asked, Answer::Rename("one".into()), cx);
    let asked = asking(&workspace, cx).expect("the second");
    answer(&asked, Answer::Rename("two".into()), cx);
    assert!(asking(&workspace, cx).is_none());
    assert_eq!(read(dir.path("b/one")), "hi");
    assert_eq!(read(dir.path("b/two")), "hi");
    assert_eq!(read(dir.path("b/note")), "old");
}
