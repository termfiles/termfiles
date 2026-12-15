//! Compress… and Extract Here: the modal opened on the files, filled in,
//! the archive made beside them, and extracted again, by the real bsdtar.

use super::file_drops::{Scratch, focus_pane, listed};
use super::name_taken::{answer, asking, cancel, offered};
use super::*;
use termfiles_ui::actions::files::Compress;
use termfiles_ui::panels::compress::{CompressDialog, offered_name};
use termfiles_ui::panels::extract::PasswordDialog;
use termfiles_ui::panels::modal::Modal as _;
use termfiles_ui::panels::name_taken::Answer;

/// Open the modal from the file pane on `dir`, with the cursor on `name`.
fn open_on(
    workspace: &Entity<Workspace>,
    dir: &Path,
    name: &str,
    cx: &mut VisualTestContext,
) -> Entity<CompressDialog> {
    focus_pane(workspace, dir, cx);
    let files = files_on(workspace, dir, cx);
    cx.update(|_, cx| {
        let pane = files.read(cx).pane.clone();
        pane.update(cx, |pane, cx| {
            pane.send(
                termfiles_files_protocol::Command::PutCursorOn(name.to_string()),
                cx,
            )
        });
    });
    cx.update(|window, cx| window.dispatch_action(Box::new(Compress), cx));
    cx.run_until_parked();
    cx.update(|_, cx| workspace.read(cx).modals.open_as())
        .expect("the modal")
}

fn name_in(dialog: &Entity<CompressDialog>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| dialog.read(cx).name_value(cx))
}

fn submit(dialog: &Entity<CompressDialog>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| dialog.update(cx, |dialog, cx| dialog.submit(window, cx)));
    cx.run_until_parked();
}

fn is_open(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .modals
            .open_as::<CompressDialog>()
            .is_some()
    })
}

/// The modal offers a name (one file: its own, without its extension),
/// zip first; Compress makes it beside the file, closes, and puts the
/// cursor on it.
#[gpui::test]
fn the_modal_makes_an_archive_beside_the_files(cx: &mut TestAppContext) {
    let dir = Scratch::new("compress");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let dialog = open_on(&workspace, &dir.path("a"), "note", cx);
    assert_eq!(name_in(&dialog, cx), "note", "its own name");

    submit(&dialog, cx);
    assert!(!is_open(&workspace, cx), "closed");
    let made = dir.path("a/note.zip");
    assert!(made.is_file(), "made");
    let files = files_on(&workspace, &dir.path("a"), cx);
    let cursor = cx.update(|_, cx| {
        let pane = files.read(cx).pane.read(cx).state();
        pane.cursor_entry().map(|entry| entry.name.clone())
    });
    assert_eq!(cursor.as_deref(), Some("note.zip"), "the cursor on it");
    let focused = cx.update(|window, cx| files.read(cx).focus.is_focused(window));
    assert!(focused, "focus back in the pane");

    // Again: the name is taken, and nothing is written over; a new name
    // is asked, numbered before the ending.
    let before = std::fs::read(&made).unwrap();
    let dialog = open_on(&workspace, &dir.path("a"), "note", cx);
    submit(&dialog, cx);
    let asked = asking(&workspace, cx).expect("a taken name asked about");
    assert_eq!(offered(&asked, cx), "note (2).zip");
    answer(&asked, Answer::Rename("note (2).zip".into()), cx);
    assert!(dir.path("a/note (2).zip").is_file());
    assert_eq!(std::fs::read(&made).unwrap(), before);
}

/// A lone folder, smart: its contents, under its name. An empty folder,
/// or a bad name, is said in the modal, which stays open.
#[gpui::test]
fn smart_contents_and_what_the_modal_refuses(cx: &mut TestAppContext) {
    let dir = Scratch::new("compress-smart");
    std::fs::create_dir(dir.path("b/empty")).unwrap();
    std::fs::write(dir.path("b/sub/inside"), "in").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());

    let dialog = open_on(&workspace, &dir.path("b"), "empty", cx);
    submit(&dialog, cx);
    assert!(is_open(&workspace, cx), "still open");
    let problem = cx.update(|_, cx| dialog.read(cx).problem().map(str::to_string));
    assert!(problem.is_some_and(|problem| problem.contains("empty")));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!is_open(&workspace, cx), "Escape closes it");

    let dialog = open_on(&workspace, &dir.path("b"), "sub", cx);
    assert_eq!(name_in(&dialog, cx), "sub");
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.pick_format(5, cx);
            dialog.type_into("name", "a/b", window, cx);
            dialog.submit(window, cx);
        })
    });
    let problem = cx.update(|_, cx| dialog.read(cx).problem().map(str::to_string));
    assert!(problem.is_some_and(|problem| problem.contains("no /")));
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.type_into("name", "sub", window, cx);
            dialog.submit(window, cx);
        })
    });
    cx.run_until_parked();
    let listed = std::process::Command::new(termfiles_core::bsdtar::BSDTAR)
        .args(["-t", "-f"])
        .arg(dir.path("b/sub.tar"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&listed.stdout),
        "inside\n",
        "its contents"
    );
}

/// Extract Here extracts the archive beside it: one file at its top
/// comes back as it was, the cursor on it.
#[gpui::test]
fn extract_here_brings_back_what_was_compressed(cx: &mut TestAppContext) {
    let dir = Scratch::new("extract");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let dialog = open_on(&workspace, &dir.path("a"), "note", cx);
    submit(&dialog, cx);
    std::fs::remove_file(dir.path("a/note")).unwrap();
    let files = files_on(&workspace, &dir.path("a"), cx);
    cx.update(|_, cx| files.update(cx, |files, cx| files.reload(cx)));
    cx.run_until_parked();

    cx.update(|_, cx| {
        let pane = files.read(cx).pane.clone();
        pane.update(cx, |pane, cx| {
            pane.send(
                termfiles_files_protocol::Command::PutCursorOn("note.zip".to_string()),
                cx,
            )
        });
    });
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(termfiles_ui::actions::files::Extract), cx)
    });
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(dir.path("a/note")).unwrap(), "hi");
    let cursor = cx.update(|_, cx| {
        let pane = files.read(cx).pane.read(cx).state();
        pane.cursor_entry().map(|entry| entry.name.clone())
    });
    assert_eq!(cursor.as_deref(), Some("note"));
    assert_eq!(listed(&workspace, &dir.path("a"), cx), ["note", "note.zip"]);
}

/// Extracting where its name is taken asks a new one, offered as the
/// pattern gives; cancelling leaves nothing, not even the hidden folder.
#[gpui::test]
fn extracting_onto_a_taken_name_asks(cx: &mut TestAppContext) {
    let dir = Scratch::new("extract-taken");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let dialog = open_on(&workspace, &dir.path("a"), "note", cx);
    submit(&dialog, cx);
    let extract = |cx: &mut VisualTestContext| {
        let files = files_on(&workspace, &dir.path("a"), cx);
        cx.update(|_, cx| {
            let pane = files.read(cx).pane.clone();
            pane.update(cx, |pane, cx| {
                pane.send(
                    termfiles_files_protocol::Command::PutCursorOn("note.zip".to_string()),
                    cx,
                )
            });
        });
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(termfiles_ui::actions::files::Extract), cx)
        });
        cx.run_until_parked();
        asking(&workspace, cx).expect("note is there already")
    };
    let on_disk = || {
        let mut names: Vec<String> = std::fs::read_dir(dir.path("a"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };

    let asked = extract(cx);
    assert_eq!(offered(&asked, cx), "note (2)");
    cancel(&asked, cx);
    assert_eq!(
        on_disk(),
        ["note", "note.zip"],
        "nothing left, hidden or not"
    );

    let asked = extract(cx);
    answer(&asked, Answer::Rename("note (2)".into()), cx);
    assert_eq!(
        std::fs::read_to_string(dir.path("a/note (2)")).unwrap(),
        "hi"
    );
    assert_eq!(on_disk(), ["note", "note (2)", "note.zip"]);
}

/// A zip made with a password asks it to be extracted, again while it is
/// wrong, and comes out with its own; Cancel gives up, leaving nothing.
#[gpui::test]
fn extracting_a_zip_with_a_password_asks_it(cx: &mut TestAppContext) {
    let dir = Scratch::new("extract-password");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let dialog = open_on(&workspace, &dir.path("a"), "note", cx);
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.type_into("password", "open sesame", window, cx);
            dialog.submit(window, cx);
        })
    });
    cx.run_until_parked();
    std::fs::remove_file(dir.path("a/note")).unwrap();

    let extract = |cx: &mut VisualTestContext| {
        let files = files_on(&workspace, &dir.path("a"), cx);
        cx.update(|_, cx| {
            let pane = files.read(cx).pane.clone();
            pane.update(cx, |pane, cx| {
                pane.send(
                    termfiles_files_protocol::Command::PutCursorOn("note.zip".to_string()),
                    cx,
                )
            });
        });
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(termfiles_ui::actions::files::Extract), cx)
        });
        cx.run_until_parked();
    };
    let on_disk = || {
        let mut names: Vec<String> = std::fs::read_dir(dir.path("a"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };

    extract(cx);
    let asked = asking_password(&workspace, cx).expect("its password asked");
    assert!(!cx.update(|_, cx| asked.read(cx).says_wrong()));
    cancel(&asked, cx);
    assert!(asking_password(&workspace, cx).is_none(), "given up");
    assert_eq!(on_disk(), ["note.zip"], "nothing left, hidden or not");

    extract(cx);
    give_password(
        &asking_password(&workspace, cx).expect("asked"),
        "open says me",
        cx,
    );
    let asked = asking_password(&workspace, cx).expect("asked again");
    assert!(
        cx.update(|_, cx| asked.read(cx).says_wrong()),
        "saying it was wrong"
    );
    give_password(&asked, "open sesame", cx);
    assert!(asking_password(&workspace, cx).is_none());
    assert_eq!(std::fs::read_to_string(dir.path("a/note")).unwrap(), "hi");
    assert_eq!(on_disk(), ["note", "note.zip"]);
}

/// The name offered goes by what is picked, smart or not.
#[test]
fn the_name_offered_is_the_one_picked_or_their_folder() {
    let dir = TempDir::new("compress-names");
    std::fs::create_dir(dir.join("photos")).unwrap();
    std::fs::write(dir.join("notes.txt"), "notes").unwrap();
    let parent = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        offered_name(&[dir.join("notes.txt")]),
        "notes",
        "without .txt"
    );
    assert_eq!(offered_name(&[dir.join("photos")]), "photos");
    let both = [dir.join("notes.txt"), dir.join("photos")];
    assert_eq!(offered_name(&both), parent, "several: their folder's");
}

/// The modal asking an archive's password, while it is open.
fn asking_password(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<PasswordDialog>> {
    cx.update(|_, cx| workspace.read(cx).modals.open_as())
}

fn give_password(dialog: &Entity<PasswordDialog>, password: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.type_password(password, window, cx);
            dialog.submit(window, cx);
        })
    });
    cx.run_until_parked();
}

/// Extract the archives called `names` in `dir`, as one go.
fn extract_all(
    workspace: &Entity<Workspace>,
    dir: &Path,
    names: &[&str],
    cx: &mut VisualTestContext,
) {
    let panel = files_on(workspace, dir, cx).entity_id();
    let paths = names.iter().map(|name| dir.join(name)).collect();
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.extract(panel, paths, window, cx)
        })
    });
}

/// Make `name.zip` in `dir`, holding the file `name`, with `password` if
/// any, and take the file away.
fn zipped_away(
    workspace: &Entity<Workspace>,
    dir: &Path,
    name: &str,
    password: &str,
    cx: &mut VisualTestContext,
) {
    std::fs::write(dir.join(name), name).unwrap();
    files_on(workspace, dir, cx).update(cx, |files, cx| files.reload(cx));
    cx.run_until_parked();
    let dialog = open_on(workspace, dir, name, cx);
    cx.update(|window, cx| {
        dialog.update(cx, |dialog, cx| {
            dialog.type_into("password", password, window, cx);
            dialog.submit(window, cx);
        })
    });
    cx.run_until_parked();
    std::fs::remove_file(dir.join(name)).unwrap();
}

/// A password asked while another is being asked waits its turn: neither
/// question is lost, nor the archives waiting after the first.
#[gpui::test]
fn passwords_are_asked_one_after_another(cx: &mut TestAppContext) {
    let dir = Scratch::new("extract-passwords");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let a = dir.path("a");
    for name in ["one", "two", "three"] {
        zipped_away(&workspace, &a, name, "open sesame", cx);
    }
    extract_all(&workspace, &a, &["one.zip", "two.zip"], cx);
    extract_all(&workspace, &a, &["three.zip"], cx);
    cx.run_until_parked();
    for _ in 0..3 {
        let dialog = asking_password(&workspace, cx).expect("a password asked");
        give_password(&dialog, "open sesame", cx);
    }
    assert!(asking_password(&workspace, cx).is_none(), "all answered");
    for name in ["one", "two", "three"] {
        assert!(a.join(name).exists(), "{name} was extracted");
    }
}

/// An archive that cannot be extracted says so, and those after it are
/// extracted all the same.
#[gpui::test]
fn an_archive_that_fails_does_not_stop_the_rest(cx: &mut TestAppContext) {
    let dir = Scratch::new("extract-failing");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let a = dir.path("a");
    zipped_away(&workspace, &a, "one", "", cx);
    std::fs::write(a.join("broken.zip"), b"PK\x03\x04 and nothing of a zip").unwrap();
    extract_all(&workspace, &a, &["broken.zip", "one.zip"], cx);
    cx.run_until_parked();
    assert!(a.join("one").exists(), "the one after it");
    let said = super::file_drops::notice(&workspace, cx).expect("why it failed");
    assert!(said.contains("broken.zip"), "{said}");
}

/// A question for the palette, asked while a modal is open, waits for it to
/// close; Escape closes each, focus going back to the pane at last.
#[gpui::test]
fn a_palette_question_waits_for_the_modal(cx: &mut TestAppContext) {
    let dir = Scratch::new("modal-then-palette");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    cx.update(|window, _| window.activate_window());
    let a = dir.path("a");
    open_on(&workspace, &a, "note", cx);
    let palette_open =
        |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).palette().is_some());
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.update(|window, cx| workspace.update(cx, |w, cx| w.ask_layout_name(window, cx)));
    cx.run_until_parked();
    assert!(is_open(&workspace, cx));
    assert!(!palette_open(cx), "it would be under the modal");

    cx.simulate_keystrokes("escape");
    assert!(!is_open(&workspace, cx));
    assert!(palette_open(cx), "its turn");
    cx.simulate_keystrokes("escape");
    assert!(!palette_open(cx));
    let files = files_on(&workspace, &a, cx);
    assert!(
        cx.update(|window, cx| files.read(cx).focus.contains_focused(window, cx)),
        "focus is back in the pane"
    );
}
