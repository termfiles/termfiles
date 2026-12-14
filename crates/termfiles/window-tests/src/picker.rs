//! termfiles as a file chooser (`termfiles pick`): Enter on a file chooses
//! it, the selection with `--multiple`; a folder is the one the pane is in;
//! a save is the name typed, asked again over a taken one; an archive is
//! chosen as a file.

use std::fs;
use std::path::PathBuf;

use super::file_drops::{Scratch, focus_pane, notice};
use super::*;
use termfiles_protocol::picking::PickRequest;
use termfiles_ui::actions::picker::{Add, Choose, OpenChosen};

/// The window on `dir`'s `a` and `b`, choosing as `request` says, into
/// `dir`'s `out`.
fn picking<'a>(
    cx: &'a mut TestAppContext,
    dir: &Scratch,
    request: PickRequest,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let request = PickRequest {
        output: Some(dir.path("out")),
        ..request
    };
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.start_picking(request, window, cx)
        })
    });
    cx.run_until_parked();
    (workspace, cx)
}

/// What was written out, a path a line.
fn chosen(dir: &Scratch) -> Vec<PathBuf> {
    fs::read_to_string(dir.path("out"))
        .unwrap_or_default()
        .lines()
        .map(PathBuf::from)
        .collect()
}

#[gpui::test]
fn enter_on_a_file_chooses_it(cx: &mut TestAppContext) {
    let dir = Scratch::new("pick-file");
    let (workspace, cx) = picking(cx, &dir, PickRequest::default());
    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(chosen(&dir), [dir.path("a/note")]);
}

#[gpui::test]
fn with_multiple_the_selection_is_chosen(cx: &mut TestAppContext) {
    let dir = Scratch::new("pick-many");
    fs::write(dir.path("a/two"), "2").unwrap();
    let request = PickRequest {
        multiple: true,
        ..PickRequest::default()
    };
    let (workspace, cx) = picking(cx, &dir, request);
    let files = files_on(&workspace, &dir.path("a"), cx);
    cx.update(|_, cx| files.update(cx, |files, cx| files.reload(cx)));
    cx.run_until_parked();
    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("ctrl-a enter");
    cx.run_until_parked();
    let mut got = chosen(&dir);
    got.sort();
    assert_eq!(got, [dir.path("a/note"), dir.path("a/two")]);
}

#[gpui::test]
fn a_folder_is_the_one_the_pane_is_in(cx: &mut TestAppContext) {
    let dir = Scratch::new("pick-folder");
    let request = PickRequest {
        directory: true,
        ..PickRequest::default()
    };
    let (workspace, cx) = picking(cx, &dir, request);
    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(
        chosen(&dir).is_empty(),
        "Enter goes into sub, choosing nothing"
    );
    cx.dispatch_action(Choose);
    cx.run_until_parked();
    assert_eq!(chosen(&dir), [dir.path("b/sub")]);
}

#[gpui::test]
fn a_save_is_the_name_typed_and_a_taken_one_is_asked_again(cx: &mut TestAppContext) {
    let dir = Scratch::new("pick-save");
    let request = PickRequest {
        save: true,
        path: Some(dir.path("a/note")),
        ..PickRequest::default()
    };
    let (workspace, cx) = picking(cx, &dir, request);
    focus_pane(&workspace, &dir.path("a"), cx);
    let name = cx
        .update(|_, cx| workspace.read(cx).picker.as_ref()?.name.clone())
        .expect("a name field");
    assert_eq!(cx.update(|_, cx| name.read(cx).value().to_string()), "note");

    cx.dispatch_action(Choose);
    cx.run_until_parked();
    assert!(chosen(&dir).is_empty(), "taken: asked again");
    let said = notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("Save again"), "{said}");
    cx.dispatch_action(Choose);
    cx.run_until_parked();
    assert_eq!(chosen(&dir), [dir.path("a/note")]);

    cx.update(|window, cx| name.update(cx, |name, cx| name.set_value("new.txt", window, cx)));
    focus_pane(&workspace, &dir.path("b"), cx);
    cx.dispatch_action(Choose);
    cx.run_until_parked();
    assert_eq!(
        chosen(&dir),
        [dir.path("b/new.txt")],
        "in the pane's folder"
    );
}

#[gpui::test]
fn an_archive_is_chosen_as_a_file(cx: &mut TestAppContext) {
    let dir = Scratch::new("pick-archive");
    fs::remove_file(dir.path("a/note")).unwrap();
    fs::write(dir.path("a/pack.zip"), "PK").unwrap();
    let (workspace, cx) = picking(cx, &dir, PickRequest::default());
    let files = files_on(&workspace, &dir.path("a"), cx);
    cx.update(|_, cx| files.update(cx, |files, cx| files.reload(cx)));
    cx.run_until_parked();
    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(chosen(&dir), [dir.path("a/pack.zip")]);
}

#[gpui::test]
fn with_multiple_files_added_in_one_folder_are_chosen_with_another(cx: &mut TestAppContext) {
    let dir = Scratch::new("pick-added");
    fs::write(dir.path("b/other"), "o").unwrap();
    let request = PickRequest {
        multiple: true,
        ..PickRequest::default()
    };
    let (workspace, cx) = picking(cx, &dir, request);
    let files = files_on(&workspace, &dir.path("b"), cx);
    cx.update(|_, cx| files.update(cx, |files, cx| files.reload(cx)));
    cx.run_until_parked();

    focus_pane(&workspace, &dir.path("a"), cx);
    cx.dispatch_action(Add);
    cx.run_until_parked();
    assert!(chosen(&dir).is_empty(), "Add chooses nothing yet");
    let added = cx.update(|_, cx| {
        workspace
            .read(cx)
            .picker
            .as_ref()
            .map(|_| termfiles_ui::panels::picker::added(cx))
            .unwrap()
    });
    assert_eq!(added, [dir.path("a/note")]);

    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("ctrl-a");
    cx.dispatch_action(Add);
    cx.dispatch_action(Choose);
    cx.run_until_parked();
    assert_eq!(chosen(&dir), [dir.path("a/note"), dir.path("b/other")]);
}

/// `dir`'s `a` and `b` file panes, and a chosen pane.
fn with_chosen_pane(dir: &Scratch) -> String {
    format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ files = {{ dir = "{}" }} }}] }},
          {{ tabs = [{{ files = {{ dir = "{}" }} }}] }},
          {{ tabs = [{{ chosen = {{}} }}] }},
        ]
        "#,
        dir.path("a").display(),
        dir.path("b").display()
    )
}

#[gpui::test]
fn the_chosen_pane_lists_what_was_added_to_remove_or_show(cx: &mut TestAppContext) {
    let dir = Scratch::new("pick-chosen-pane");
    fs::write(dir.path("b/other"), "o").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &with_chosen_pane(&dir));
    // Gaining focus is noted only in an active window.
    cx.update(|window, _| window.activate_window());
    let request = PickRequest {
        multiple: true,
        output: Some(dir.path("out")),
        ..PickRequest::default()
    };
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.start_picking(request, window, cx)
        })
    });
    let b = files_on(&workspace, &dir.path("b"), cx);
    cx.update(|_, cx| b.update(cx, |files, cx| files.reload(cx)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("chosen-0").is_none(), "nothing added yet");

    focus_pane(&workspace, &dir.path("a"), cx);
    cx.dispatch_action(Add);
    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("ctrl-a");
    cx.dispatch_action(Add);
    cx.run_until_parked();
    assert!(cx.debug_bounds("chosen-1").is_some(), "both listed");

    // Remove takes the first back, and the row does not show it too.
    let remove = cx.debug_bounds("chosen-remove-0").expect("a Remove");
    cx.simulate_click(remove.center(), Modifiers::none());
    cx.run_until_parked();
    let added = cx.update(|_, cx| {
        workspace
            .read(cx)
            .picker
            .as_ref()
            .map(|_| termfiles_ui::panels::picker::added(cx))
            .unwrap()
    });
    assert_eq!(added, [dir.path("b/other")]);
    assert!(cx.debug_bounds("chosen-1").is_none(), "one left");

    // A click on a row shows it in the file pane, the cursor on it: from
    // another row.
    fs::write(dir.path("b/first"), "f").unwrap();
    cx.update(|_, cx| b.update(cx, |files, cx| files.reload(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        b.update(cx, |files, cx| {
            files.send(
                termfiles_files_protocol::Command::PutCursorOn("first".into()),
                cx,
            )
        })
    });
    let row = cx.debug_bounds("chosen-0").expect("the one left");
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();
    let cursor = cx.update(|_, cx| {
        b.read(cx)
            .pane
            .read(cx)
            .state()
            .cursor_entry()
            .map(|entry| entry.path.clone())
    });
    assert_eq!(cursor, Some(dir.path("b/other")));
}

#[gpui::test]
fn open_chosen_opens_a_chosen_pane(cx: &mut TestAppContext) {
    let dir = Scratch::new("pick-open-chosen");
    let request = PickRequest {
        multiple: true,
        ..PickRequest::default()
    };
    let (workspace, cx) = picking(cx, &dir, request);
    let chosen = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            workspace
                .read(cx)
                .all_panels(cx)
                .into_iter()
                .filter(|panel| matches!(panel, termfiles_ui::panels::panel::Panel::Chosen(_)))
                .count()
        })
    };
    assert_eq!(chosen(cx), 0);
    cx.dispatch_action(OpenChosen);
    cx.run_until_parked();
    assert_eq!(chosen(cx), 1);
}

#[gpui::test]
fn the_bar_names_the_keys_the_keymap_binds_now(cx: &mut TestAppContext) {
    let dir = Scratch::new("pick-hint");
    let request = PickRequest {
        multiple: true,
        ..PickRequest::default()
    };
    let (workspace, cx) = picking(cx, &dir, request.clone());
    focus_pane(&workspace, &dir.path("a"), cx);
    let hint = |cx: &mut VisualTestContext| {
        cx.update(|window, _| termfiles_ui::panels::picker::picking_hint(&request, true, window))
    };
    assert!(hint(cx).contains("Shift+Enter adds"), "{}", hint(cx));

    cx.update(|_, cx| {
        let row = termfiles_ui::keymap::Binding {
            keys: std::borrow::Cow::Borrowed("alt-a"),
            action: std::borrow::Cow::Borrowed("picker::Add"),
            context: std::borrow::Cow::Borrowed("Picking"),
            args: None,
            steps: Vec::new(),
        };
        termfiles_ui::keymap::install(&[row], cx).expect("the row loads");
    });
    assert!(hint(cx).contains("Alt+A adds"), "{}", hint(cx));
}
