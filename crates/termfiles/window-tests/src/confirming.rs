//! `[confirm]`: a change to files asked about first where it says to, and
//! only there. (A changed archive is asked about in [`super::archives`].)

use super::file_drops::{Scratch, drag, focus_pane, listed};
use super::*;
use termfiles_ui::settings::{ConfirmSettings, Settings};

/// The workspace `scratch` lays out, with `confirm` in effect.
fn with_confirm<'a>(
    cx: &'a mut TestAppContext,
    scratch: &Scratch,
    confirm: ConfirmSettings,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        termfiles_ui::settings::install(
            cx,
            Settings {
                confirm,
                ..Default::default()
            },
        )
    });
    let (workspace, _, cx) = workspace_from(cx, &scratch.layout());
    (workspace, cx)
}

fn asking_everything() -> ConfirmSettings {
    ConfirmSettings {
        copy: true,
        moves: true,
        rename: true,
        trash: true,
        delete: true,
        archive: true,
    }
}

/// The question the palette asks, if it is open: its rows.
fn asked(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Vec<String>> {
    cx.update(|_, cx| {
        let palette = workspace.read(cx).palette.as_ref()?;
        Some(palette.titles(cx))
    })
}

fn answer(workspace: &Entity<Workspace>, row: usize, cx: &mut VisualTestContext) {
    cx.update(|window, cx| workspace.update(cx, |w, cx| w.run_palette(row, window, cx)));
    cx.run_until_parked();
}

/// A move by a drop, a copy by a paste, a rename and the trash each ask
/// first; cancelling leaves the files as they were, and confirming does
/// it.
#[gpui::test]
fn each_change_asks_first_where_it_is_set_to(cx: &mut TestAppContext) {
    let dir = Scratch::new("confirm-each");
    let (workspace, cx) = with_confirm(cx, &dir, asking_everything());
    let (note, moved) = (dir.path("a/note"), dir.path("b/note"));

    let row = format!("file-row {}", note.display());
    let header = format!("files-header {}", dir.path("b").display());
    drag(row.clone(), header.clone(), Modifiers::none(), cx);
    let rows = asked(&workspace, cx).expect("asked");
    assert!(rows[0].starts_with("Move note into "), "{rows:?}");
    assert_eq!(rows[1], "Cancel");
    answer(&workspace, 1, cx);
    assert!(note.exists() && !moved.exists(), "cancelled");
    drag(row, header, Modifiers::none(), cx);
    answer(&workspace, 0, cx);
    assert!(!note.exists() && moved.exists(), "moved");

    focus_pane(&workspace, &dir.path("b"), cx);
    let in_b = files_on(&workspace, &dir.path("b"), cx);
    cx.update(|_, cx| {
        let pane = in_b.read(cx).pane.clone();
        pane.update(cx, |pane, cx| {
            pane.send(
                termfiles_files_protocol::Command::PutCursorOn("note".to_string()),
                cx,
            )
        });
    });
    cx.simulate_keystrokes("ctrl-c");
    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    let rows = asked(&workspace, cx).expect("asked");
    assert!(rows[0].starts_with("Copy note into "), "{rows:?}");
    answer(&workspace, 0, cx);
    assert!(note.exists() && moved.exists(), "copied");

    cx.simulate_keystrokes("f2");
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("renamed");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        asked(&workspace, cx).expect("asked after the name")[0],
        "Rename note to renamed"
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(dir.path("a/renamed").exists() && !note.exists(), "renamed");

    cx.simulate_keystrokes("delete");
    cx.run_until_parked();
    assert_eq!(
        asked(&workspace, cx).expect("asked")[0],
        "Move renamed to the trash"
    );
    answer(&workspace, 1, cx);
    assert!(dir.path("a/renamed").exists(), "cancelled, not trashed");
}

/// Making a file asks its name, which is asking enough: nothing more is
/// asked, whatever `[confirm]` says.
#[gpui::test]
fn making_a_file_asks_only_its_name(cx: &mut TestAppContext) {
    let dir = Scratch::new("confirm-make");
    let (workspace, cx) = with_confirm(cx, &dir, asking_everything());
    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("made");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(dir.path("a/made").exists());
    assert_eq!(asked(&workspace, cx), None);
}

/// With nothing set, only deleting permanently asks; set off, it does not
/// either. A drop back where a file is asks nothing, as it does nothing.
#[gpui::test]
fn what_is_not_set_goes_ahead_unasked(cx: &mut TestAppContext) {
    let dir = Scratch::new("confirm-none");
    let unasked = ConfirmSettings {
        delete: false,
        moves: true,
        ..ConfirmSettings::default()
    };
    let (workspace, cx) = with_confirm(cx, &dir, unasked);

    drag(
        format!("file-row {}", dir.path("a/note").display()),
        format!("files-header {}", dir.path("a").display()),
        Modifiers::none(),
        cx,
    );
    assert_eq!(asked(&workspace, cx), None, "a drop onto its own pane");

    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("shift-delete");
    cx.run_until_parked();
    assert_eq!(asked(&workspace, cx), None);
    assert!(!dir.path("a/note").exists(), "deleted unasked");
    assert_eq!(listed(&workspace, &dir.path("a"), cx), Vec::<String>::new());
}
