//! The places pane: a click on one of its folders feeds it to the panes it
//! feeds its directory, and says how to name them where it feeds none; and
//! the list is edited in it.

use std::fs;
use std::sync::{Arc, Mutex};

use super::file_drops::{drag, notice};
use super::preview::{shown, the_preview};
use super::*;
use gpui::{Modifiers, MouseButton, point, px};
use termfiles_protocol::drives::{EjectError, Ejected};
use termfiles_protocol::work::Command;
use termfiles_ui::actions::workspace::{ClosePanel, FeedDirectory, OpenPlaces, SplitPane};
use termfiles_ui::panels::panel::Panel;
use termfiles_ui::places::{Drive, Listed, Place};

/// Two folders listed, `a` and `b`, in `dir`.
fn list(dir: &TempDir, cx: &mut VisualTestContext) -> (PathBuf, PathBuf) {
    let (a, b) = (dir.join("a"), dir.join("b"));
    for each in [&a, &b] {
        fs::create_dir_all(each).unwrap();
    }
    let place = |path: &PathBuf, icon: &str| Place {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path: path.clone(),
        icon: icon.into(),
    };
    let places = vec![place(&a, "folder"), place(&b, "download")];
    cx.update(|_, cx| {
        termfiles_ui::places::install(
            cx,
            Listed {
                places,
                edited: false,
            },
        )
    });
    redraw(cx);
    (a, b)
}

/// Click the `ix`th place listed.
fn click_place(ix: usize, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(format!("place {ix}").leak())
        .unwrap_or_else(|| panic!("place {ix} drawn"))
        .center();
    cx.simulate_click(at, gpui::Modifiers::none());
    redraw(cx);
}

#[gpui::test]
fn a_folder_clicked_goes_to_the_panes_it_feeds(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-fed");
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ places = { feeds = [{ dir = ["files", "pv"] }] } }] },
          { tabs = [{ files = { name = "files", dir = "/" } }] },
          { tabs = [{ preview = { name = "pv" } }] },
          { tabs = [{ files = { dir = "/" } }] },
        ]
        "#,
    );
    let (a, b) = list(&dir, cx);
    let files = file_panels(&workspace, cx);
    let preview = the_preview(&workspace, cx);

    click_place(1, cx);
    wait_until("the file pane went to b", cx, |cx| {
        cwd_of(&files[0], cx) == b
    });
    assert_eq!(shown(&preview, cx).0, Some(b.clone()));
    assert_eq!(cwd_of(&files[1], cx), Path::new("/"), "not fed");

    click_place(0, cx);
    wait_until("the file pane went to a", cx, |cx| {
        cwd_of(&files[0], cx) == a
    });
    assert_eq!(shown(&preview, cx).0, Some(a));
    assert_eq!(notice(&workspace, cx), None);
}

/// Feed ▸ Directory To… on a places pane offers the panes that take a
/// directory; with none chosen yet, a click says how to choose them.
#[gpui::test]
fn a_places_pane_feeding_nothing_says_how_to_feed(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-unfed");
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ places = {} }] },
          { tabs = [{ files = { dir = "/" } }, { log = {} }] },
        ]
        "#,
    );
    list(&dir, cx);
    click_place(0, cx);
    let said = notice(&workspace, cx).expect("a notice");
    assert!(said.contains("Feed ▸ Directory To…"), "{said}");
    let files = file_panels(&workspace, cx);
    assert_eq!(cwd_of(&files[0], cx), Path::new("/"));

    let places = group_panels(&workspace, cx)[0];
    cx.dispatch_action(FeedDirectory(places.into()));
    cx.run_until_parked();
    let rows = cx.update(|_window, cx| {
        workspace
            .read(cx)
            .palette()
            .map(|palette| palette.titles(cx))
            .unwrap_or_default()
    });
    assert_eq!(rows.len(), 1, "the file pane, not the log: {rows:?}");
    assert!(rows[0].contains("File pane"), "{rows:?}");
}

/// A places pane listing `a` and `b`, kept in `kept.toml`, beside a file pane
/// on a folder holding `c`, `d` and the file `note`, all in `dir`.
fn editing<'a>(
    dir: &TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    for each in ["a", "b", "from/c", "from/d"] {
        fs::create_dir_all(dir.join(each)).unwrap();
    }
    fs::write(dir.join("from/note"), "").unwrap();
    let place = |name: &str| Place {
        name: name.into(),
        path: dir.join(name),
        icon: "folder".into(),
    };
    let places = vec![place("a"), place("b")];
    cx.update(|cx| install_places(dir.join("kept.toml"), places, cx));
    let layout = format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ places = {{}} }}] }},
          {{ tabs = [{{ files = {{ dir = {:?} }} }}] }},
        ]
        "#,
        dir.join("from")
    );
    let (workspace, _, cx) = workspace_from(cx, &layout);
    redraw(cx);
    (workspace, cx)
}

/// The names listed.
fn names(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| {
        { termfiles_ui::places::get(cx).iter() }
            .map(|place| place.name.clone())
            .collect()
    })
}

/// Where row `ix` is, and `down` from its middle.
fn row(ix: usize, down: f32, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
    let bounds = cx
        .debug_bounds(format!("place {ix}").leak())
        .expect("a row");
    bounds.center() + point(px(0.0), px(down))
}

/// Drag from `from` to `to`, and look for the line at gap `gap` on the way.
fn drag_to_gap(
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    gap: usize,
    cx: &mut VisualTestContext,
) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    // The first move begins the drag; the pane hears of the next.
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    redraw(cx);
    assert!(
        cx.debug_bounds(format!("places-gap {gap}").leak())
            .is_some(),
        "a line at {gap}"
    );
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    redraw(cx);
}

/// Right-click `at`, and choose the item `down` rows into the menu by keys.
fn choose_in_menu(at: gpui::Point<gpui::Pixels>, down: usize, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    redraw(cx);
    for _ in 0..down {
        cx.simulate_keystrokes("down");
    }
    cx.simulate_keystrokes("enter");
    redraw(cx);
}

#[gpui::test]
fn a_folder_dropped_is_listed_where_the_line_shows(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-add");
    let (workspace, cx) = editing(&dir, cx);
    let entry = |name: &str| format!("file-row {}", dir.join("from").join(name).display());
    let at = |name: &str, cx: &mut VisualTestContext| {
        cx.debug_bounds(entry(name).leak())
            .expect("an entry")
            .center()
    };

    let (from, to) = (at("c", cx), row(1, -8.0, cx));
    drag_to_gap(from, to, 1, cx);
    assert_eq!(names(cx), ["a", "c", "b"]);
    let (from, to) = (at("d", cx), row(2, 60.0, cx));
    drag_to_gap(from, to, 3, cx);
    assert_eq!(names(cx), ["a", "c", "b", "d"]);
    assert!(dir.join("from/c").is_dir(), "only listed");

    // A file is no place to go to.
    let note = entry("note");
    drag(note, "place 0".into(), Modifiers::none(), cx);
    assert_eq!(names(cx), ["a", "c", "b", "d"]);
    let said = notice(&workspace, cx).expect("a notice");
    assert!(said.contains("folders only"), "{said}");

    let kept = fs::read_to_string(dir.join("kept.toml")).expect("the list kept");
    assert_eq!(kept.matches("[[places.dirs]]").count(), 4, "{kept}");
}

#[gpui::test]
fn a_place_is_dragged_along_the_list(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-move");
    let (workspace, cx) = editing(&dir, cx);
    let (from, to) = (row(0, 0.0, cx), row(1, 8.0, cx));
    drag_to_gap(from, to, 2, cx);
    assert_eq!(names(cx), ["b", "a"]);
    let (from, to) = (row(1, 0.0, cx), row(0, -8.0, cx));
    drag_to_gap(from, to, 0, cx);
    assert_eq!(names(cx), ["a", "b"]);

    // One that is not there now is moved too.
    fs::remove_dir(dir.join("a")).unwrap();
    let (from, to) = (row(0, 0.0, cx), row(1, 8.0, cx));
    drag_to_gap(from, to, 2, cx);
    assert_eq!(names(cx), ["b", "a"]);
    assert_eq!(notice(&workspace, cx), None, "a drag is no click");
}

/// On its header, on a folder's row, and with Ctrl, which copies files.
#[gpui::test]
fn a_file_pane_goes_into_a_place_dropped_on_it(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-go");
    let (workspace, cx) = editing(&dir, cx);
    let files = file_panels(&workspace, cx).remove(0);
    let from = dir.join("from");
    for (onto, modifiers) in [
        (
            format!("files-header {}", from.display()),
            Modifiers::none(),
        ),
        (
            format!("file-row {}", from.join("c").display()),
            Modifiers::none(),
        ),
        (
            format!("file-row {}", from.join("c").display()),
            Modifiers::control(),
        ),
    ] {
        drag("place 0".into(), onto.clone(), modifiers, cx);
        wait_until("the file pane went to a", cx, |cx| {
            cwd_of(&files, cx) == dir.join("a")
        });
        assert!(dir.join("a").is_dir(), "{onto}: not moved");
        assert!(
            !from.join("a").exists() && !from.join("c/a").exists(),
            "{onto}"
        );
        files.update(cx, |files, cx| files.navigate_to(from.clone(), cx));
        cx.run_until_parked();
        redraw(cx);
    }
    assert_eq!(names(cx), ["a", "b"]);
    assert_eq!(notice(&workspace, cx), None);
}

#[gpui::test]
fn a_place_is_removed_and_the_list_reset_by_the_menu(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-remove");
    let (_workspace, cx) = editing(&dir, cx);
    let at = row(0, 0.0, cx);
    choose_in_menu(at, 3, cx);
    assert_eq!(names(cx), ["b"]);
    assert!(dir.join("a").is_dir(), "only off the list");

    // Beside the rows, the menu has no place to remove.
    let at = row(0, 60.0, cx);
    choose_in_menu(at, 1, cx);
    assert_eq!(names(cx), ["a", "b"]);
    assert!(!dir.join("kept.toml").exists());
}

/// Focus the places pane, as a click beside its rows does.
fn focus_places(cx: &mut VisualTestContext) {
    let at = row(0, 80.0, cx);
    cx.simulate_click(at, Modifiers::none());
    redraw(cx);
}

#[gpui::test]
fn keys_go_through_the_places_and_open_one(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-keys");
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ places = { feeds = [{ dir = ["files"] }] } }] },
          { tabs = [{ files = { name = "files", dir = "/" } }] },
        ]
        "#,
    );
    let (a, b) = list(&dir, cx);
    let files = file_panels(&workspace, cx).remove(0);
    focus_places(cx);
    for (keys, to) in [
        ("enter", &a),
        // Past the end it stays on the last.
        ("down down down enter", &b),
        ("up enter", &a),
        ("end enter", &b),
        ("home up enter", &a),
    ] {
        cx.simulate_keystrokes(keys);
        wait_until(keys, cx, |cx| cwd_of(&files, cx) == *to);
    }
    // From the one clicked on.
    click_place(1, cx);
    cx.simulate_keystrokes("up enter");
    wait_until("up from the click", cx, |cx| cwd_of(&files, cx) == a);
}

#[gpui::test]
fn keys_move_and_remove_the_place_under_the_cursor(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-edit-keys");
    let (_workspace, cx) = editing(&dir, cx);
    focus_places(cx);
    cx.simulate_keystrokes("alt-up");
    assert_eq!(names(cx), ["a", "b"], "at the top already");
    cx.simulate_keystrokes("alt-down");
    assert_eq!(names(cx), ["b", "a"]);
    cx.simulate_keystrokes("alt-down");
    assert_eq!(names(cx), ["b", "a"], "at the bottom already");
    // The cursor went along with it.
    cx.simulate_keystrokes("alt-up");
    assert_eq!(names(cx), ["a", "b"]);
    cx.simulate_keystrokes("delete");
    assert_eq!(names(cx), ["b"]);
    assert!(dir.join("a").is_dir(), "only off the list");
    cx.simulate_keystrokes("delete");
    assert_eq!(names(cx), Vec::<String>::new());
    // With none left, no key does anything.
    cx.simulate_keystrokes("down up end enter alt-up alt-down delete");
    assert_eq!(names(cx), Vec::<String>::new());
    cx.dispatch_action(termfiles_ui::actions::places::Reset);
    assert_eq!(names(cx), ["a", "b"]);
}

/// Whether a name is being typed in a row.
fn typing(cx: &mut VisualTestContext) -> bool {
    redraw(cx);
    cx.debug_bounds("place-name-field").is_some()
}

#[gpui::test]
fn a_name_being_typed_is_where_the_name_was(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-rename-at");
    let (workspace, cx) = editing(&dir, cx);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    focus_places(cx);
    cx.simulate_keystrokes("down f2");
    redraw(cx);
    let row = cx.debug_bounds("place 1").expect("the row");
    let typed = cx.update(|_, cx| {
        let panels = workspace.read(cx).all_panels(cx);
        { panels.into_iter() }.find_map(|panel| match panel {
            Panel::Places(places) => places.read(cx).typed_at(cx),
            _ => None,
        })
    });
    let typed = typed.expect("a name being typed");
    assert_eq!(typed.center().y, row.center().y, "{typed:?} in {row:?}");
}

#[gpui::test]
fn a_place_is_renamed_in_its_row(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-rename");
    let (_workspace, cx) = editing(&dir, cx);
    // A field hears that focus left it only in an active window.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    focus_places(cx);
    cx.simulate_keystrokes("down f2");
    assert!(typing(cx));
    // All of the old name is selected, and the list's keys are the field's.
    cx.simulate_input("Codex");
    cx.simulate_keystrokes("backspace home delete alt-up");
    assert_eq!(names(cx), ["a", "b"], "not set yet, and none moved");
    cx.simulate_keystrokes("enter");
    assert!(!typing(cx));
    assert_eq!(names(cx), ["a", "ode"]);
    assert!(dir.join("b").is_dir(), "the folder keeps its name");
    let kept = fs::read_to_string(dir.join("kept.toml")).unwrap();
    assert!(kept.contains("name = \"ode\""), "{kept}");

    // Escape leaves it, and gives the list its keys back.
    cx.simulate_keystrokes("f2");
    cx.simulate_input("other");
    cx.simulate_keystrokes("escape");
    assert!(!typing(cx));
    assert_eq!(names(cx), ["a", "ode"]);
    cx.simulate_keystrokes("alt-up");
    assert_eq!(names(cx), ["ode", "a"]);

    // Empty, it is the folder's name again; a click elsewhere sets it.
    cx.simulate_keystrokes("f2 backspace");
    let at = row(1, 60.0, cx);
    cx.simulate_click(at, Modifiers::none());
    assert!(!typing(cx));
    assert_eq!(names(cx), ["b", "a"]);

    // From the menu too, on the place right-clicked.
    let at = row(1, 0.0, cx);
    choose_in_menu(at, 1, cx);
    assert!(typing(cx));
    cx.simulate_input("last");
    cx.simulate_keystrokes("enter");
    assert_eq!(names(cx), ["b", "last"]);
}

#[gpui::test]
fn a_place_is_given_another_icon(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-icon");
    let (workspace, cx) = editing(&dir, cx);
    let icons = |cx: &mut VisualTestContext| -> Vec<String> {
        cx.update(|_, cx| {
            { termfiles_ui::places::get(cx).iter() }
                .map(|place| place.icon.clone())
                .collect()
        })
    };
    let at = row(1, 0.0, cx);
    choose_in_menu(at, 2, cx);
    let first = cx.update(|_, cx| {
        let palette = workspace.read(cx).palette().expect("the icons asked");
        palette.titles(cx).swap_remove(0)
    });
    assert_eq!(first, "folder (now)");
    cx.simulate_input("hard-drive");
    cx.simulate_keystrokes("enter");
    redraw(cx);
    let now = icons(cx);
    assert_eq!(now[0], "folder");
    assert!(now[1].starts_with("hard-drive"), "{now:?}");

    // Of the one under the cursor, by its action; Escape changes nothing.
    focus_places(cx);
    cx.dispatch_action(termfiles_ui::actions::places::ChangeIcon);
    redraw(cx);
    cx.simulate_keystrokes("escape");
    assert_eq!(icons(cx), now);
}

/// A drive called `name`, mounted `at` a folder if it is.
fn drive(name: &str, at: Option<PathBuf>) -> Drive {
    Drive {
        label: Some(name.into()),
        size: 0,
        icon: "usb".into(),
        at,
        id: Some(format!("id-{name}")),
    }
}

/// List `names`, folders in `dir`, as the drives mounted.
fn mount(names: &[&str], dir: &TempDir, cx: &mut VisualTestContext) {
    let drives = { names.iter() }
        .map(|name| {
            let path = dir.join(name);
            fs::create_dir_all(&path).unwrap();
            drive(name, Some(path))
        })
        .collect();
    cx.update(|_, cx| termfiles_ui::places::install_drives(cx, drives));
    redraw(cx);
}

/// Whether row `ix` is drawn.
fn drawn(ix: usize, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(format!("place {ix}").leak()).is_some()
}

#[gpui::test]
fn drives_come_and_go_under_the_places_and_are_gone_to_as_they_are(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-drives");
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ places = { feeds = [{ dir = ["files"] }] } }] },
          { tabs = [{ files = { name = "files", dir = "/" } }] },
        ]
        "#,
    );
    let (_, b) = list(&dir, cx);
    let files = file_panels(&workspace, cx).remove(0);
    assert!(!drawn(2, cx) && cx.debug_bounds("places-divider").is_none());

    mount(&["stick", "disk"], &dir, cx);
    let line = cx
        .debug_bounds("places-divider")
        .expect("a line")
        .center()
        .y;
    assert!(row(1, 0.0, cx).y < line && line < row(2, 0.0, cx).y);
    click_place(2, cx);
    wait_until("a click", cx, |cx| cwd_of(&files, cx) == dir.join("stick"));
    // The keys go on from the places to the drives, and back.
    cx.simulate_keystrokes("end enter");
    wait_until("the last", cx, |cx| cwd_of(&files, cx) == dir.join("disk"));
    cx.simulate_keystrokes("up up enter");
    wait_until("a place", cx, |cx| cwd_of(&files, cx) == b);

    // The cursor's row gone, it is on the last there is.
    cx.simulate_keystrokes("end");
    mount(&["disk"], &dir, cx);
    assert!(drawn(2, cx) && !drawn(3, cx));
    cx.simulate_keystrokes("enter");
    wait_until("the one left", cx, |cx| {
        cwd_of(&files, cx) == dir.join("disk")
    });
    mount(&[], &dir, cx);
    assert!(!drawn(2, cx) && cx.debug_bounds("places-divider").is_none());
}

/// A drive is not edited: keys that would say so, and the menu does not
/// offer to. Dragged up among the places, it is one of them.
#[gpui::test]
fn a_drive_is_not_edited_until_it_is_made_a_place(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-drive-edit");
    let (workspace, cx) = editing(&dir, cx);
    mount(&["stick"], &dir, cx);
    // Beside the rows, under the last.
    let beside = row(2, 60.0, cx);
    cx.simulate_click(beside, Modifiers::none());
    cx.simulate_keystrokes("end");
    for key in ["delete", "f2", "alt-up"] {
        cx.update(|_, cx| workspace.update(cx, |workspace, _| workspace.notice = None));
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        let said = notice(&workspace, cx).expect(key);
        assert!(said.starts_with("stick is listed for as long as"), "{said}");
    }
    assert!(!typing(cx));
    assert_eq!(names(cx), ["a", "b"]);

    // A place's menu begins with Rename; a drive's with Eject, of a drive that
    // is not there.
    let at = row(2, 0.0, cx);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    redraw(cx);
    cx.simulate_keystrokes("down enter");
    redraw(cx);
    assert!(!typing(cx), "no Rename");
    assert_eq!(names(cx), ["a", "b"]);

    let (from, to) = (row(2, 0.0, cx), row(1, -10.0, cx));
    drag_to_gap(from, to, 1, cx);
    assert_eq!(names(cx), ["a", "stick", "b"]);
    assert!(drawn(2, cx) && !drawn(3, cx), "listed once");
    mount(&[], &dir, cx);
    assert_eq!(names(cx), ["a", "stick", "b"], "a place, mounted or not");
}

/// The row of a folder where a file system is mounted says what is free on it,
/// beside its name where both fit; the row of any other folder says nothing.
#[gpui::test]
fn a_row_says_what_is_free_where_a_drive_is_mounted(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-space");
    let (_workspace, cx) = editing(&dir, cx);
    let place = |name: &str, path: &Path| Place {
        name: name.into(),
        path: path.into(),
        icon: "folder".into(),
    };
    let list = |name: &str, cx: &mut VisualTestContext| {
        let places = vec![place(name, Path::new("/")), place("a", &dir.join("a"))];
        cx.update(|_, cx| {
            termfiles_ui::places::install(
                cx,
                Listed {
                    places,
                    edited: false,
                },
            )
        });
        redraw(cx);
        cx.run_until_parked();
        redraw(cx);
    };
    // Whether what is free on row `ix` is on the row's line, if it is said.
    let beside = |ix: usize, cx: &mut VisualTestContext| {
        let row = cx
            .debug_bounds(format!("place {ix}").leak())
            .expect("a row");
        cx.debug_bounds(format!("place-free {ix}").leak())
            .map(|free| row.contains(&free.center()) && free.right() <= row.right())
    };
    list("/", cx);
    assert_eq!(beside(0, cx), Some(true));
    assert_eq!(beside(1, cx), None, "a folder on it");
    list(&"a long name ".repeat(40), cx);
    assert_eq!(beside(0, cx), Some(false), "out of sight, for the name");
}

/// Have the core answer the mounting and ejecting of a drive as these say,
/// and note which are asked for.
fn answer_drives(
    mounted: Result<PathBuf, String>,
    ejected: Result<Ejected, EjectError>,
    cx: &mut VisualTestContext,
) -> Arc<Mutex<Vec<String>>> {
    let asked = Arc::<Mutex<Vec<String>>>::default();
    let noted = asked.clone();
    let core = termfiles_core::Core::new(None);
    let answering = termfiles_ui::work::Core::new(Arc::new(move |command| match command {
        Command::MountDrive(id, answer) => {
            noted.lock().unwrap().push(format!("mount {id}"));
            answer.give(mounted.clone());
        }
        Command::EjectDrive(id, answer) => {
            noted.lock().unwrap().push(format!("eject {id}"));
            answer.give(ejected.clone());
        }
        command => core.handle(command),
    }));
    cx.update(|_, cx| answering.install(cx));
    asked
}

/// A places pane feeding a file pane, and a terminal in `terminal`.
fn with_terminal<'a>(
    terminal: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Workspace>, &'a mut VisualTestContext) {
    let layout = format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ places = {{ feeds = [{{ dir = ["files"] }}] }} }}] }},
          {{ tabs = [{{ files = {{ name = "files", dir = "/" }} }}] }},
          {{ tabs = [{{ terminal = {{ dir = {terminal:?}, shell = "@cat@" }} }}] }},
        ]
        "#
    );
    let (workspace, _, cx) = workspace_from(cx, &layout);
    (workspace, cx)
}

#[gpui::test]
fn a_drive_that_is_not_mounted_is_mounted_and_gone_to(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-mount");
    let (workspace, cx) = with_terminal(Path::new("/"), cx);
    let files = file_panels(&workspace, cx).remove(0);
    let (a, _) = list(&dir, cx);
    cx.update(|_, cx| termfiles_ui::places::install_drives(cx, vec![drive("stick", None)]));
    redraw(cx);

    let asked = answer_drives(Ok(a.clone()), Ok(Ejected::Safe), cx);
    click_place(2, cx);
    wait_until("the file pane went to it", cx, |cx| cwd_of(&files, cx) == a);
    assert_eq!(*asked.lock().unwrap(), ["mount id-stick"]);
    assert_eq!(notice(&workspace, cx), None, "nothing waited for any more");

    answer_drives(Err("no such luck".into()), Ok(Ejected::Safe), cx);
    click_place(2, cx);
    cx.run_until_parked();
    assert_eq!(
        notice(&workspace, cx).as_deref(),
        Some("stick is not mounted: no such luck")
    );
}

/// Eject says when a drive can be unplugged, or what keeps it from being: from
/// its menu, by the action, and for a place that a drive is mounted on.
#[gpui::test]
fn a_drive_is_ejected_and_what_comes_of_it_is_said(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-eject");
    let stick = dir.join("stick");
    fs::create_dir_all(&stick).unwrap();
    let (workspace, cx) = with_terminal(&stick, cx);
    let (a, _) = list(&dir, cx);
    let drives = vec![drive("on-a", Some(a)), drive("stick", Some(stick.clone()))];
    cx.update(|_, cx| termfiles_ui::places::install_drives(cx, drives));
    redraw(cx);

    // `on-a` is the place `a`, so `stick` is after `b`.
    let asked = answer_drives(Err(String::new()), Ok(Ejected::Safe), cx);
    let at = row(2, 0.0, cx);
    choose_in_menu(at, 1, cx);
    cx.run_until_parked();
    assert_eq!(*asked.lock().unwrap(), ["eject id-stick"]);
    assert_eq!(
        notice(&workspace, cx).as_deref(),
        Some("stick can be unplugged")
    );

    let eject = |key: &str, ejected, cx: &mut VisualTestContext| {
        let asked = answer_drives(Err(String::new()), ejected, cx);
        cx.simulate_keystrokes(key);
        cx.dispatch_action(termfiles_ui::actions::places::Eject);
        cx.run_until_parked();
        let asked = asked.lock().unwrap().clone();
        (asked, notice(&workspace, cx).expect("a notice"))
    };
    focus_places(cx);
    let (asked, said) = eject("home", Ok(Ejected::PartStillMounted(vec!["/x".into()])), cx);
    assert_eq!(asked, ["eject id-on-a"], "the drive the place is on");
    assert_eq!(
        said,
        "on-a is unmounted. Do not unplug it yet: /x is on the same drive"
    );
    let in_use = Err(EjectError::InUse(vec!["mpv".into()]));
    let (_, said) = eject("home", in_use.clone(), cx);
    assert_eq!(said, "on-a is in use by mpv");
    let (_, said) = eject("end", in_use, cx);
    assert!(said.starts_with("stick is in use by Terminal"), "{said}");
    let (asked, said) = eject("home down", Ok(Ejected::Safe), cx);
    assert_eq!(asked, Vec::<String>::new());
    assert_eq!(said, "b is not a drive that can be ejected");
}

/// Open the places pane of `pane`, as its menu item does, and hand back the
/// places panes there are then.
fn open_places(
    workspace: &Entity<Workspace>,
    pane: EntityId,
    cx: &mut VisualTestContext,
) -> Vec<EntityId> {
    cx.dispatch_action(OpenPlaces(pane.into()));
    redraw(cx);
    places_panels(workspace, cx)
}

fn places_panels(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<EntityId> {
    cx.update(|_, cx| {
        { workspace.read(cx).all_panels(cx).into_iter() }
            .filter(|panel| matches!(panel, Panel::Places(_)))
            .map(|panel| panel.id())
            .collect()
    })
}

/// How wide each group is drawn, left to right.
fn widths(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<f32> {
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        { tab_groups(workspace.dock.read(cx)).into_iter() }
            .map(|node| workspace.dock_shared.bounds(node).expect("drawn"))
            .map(|drawn| f32::from(drawn.size.width))
            .collect()
    })
}

fn has_focus(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<EntityId> {
    cx.update(|window, cx| Some(workspace.read(cx).focused_panel(window, cx)?.id()))
}

/// It opens at the pane's left, taking room of that pane alone, feeds it, and
/// closes once it and those split from it have.
#[gpui::test]
fn a_places_pane_opens_for_a_file_pane(cx: &mut TestAppContext) {
    let dir = TempDir::new("places-opened");
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { size = "40%", tabs = [{ files = { dir = "/" } }] },
          { size = "60%", tabs = [{ files = { dir = "/" } }] },
        ]
        "#,
    );
    cx.update(|window, _| window.activate_window());
    cx.simulate_resize(gpui::size(px(1500.0), px(800.0)));
    redraw(cx);
    let (_, b) = list(&dir, cx);
    let before = widths(&workspace, cx);
    let ids: Vec<EntityId> = { file_panels(&workspace, cx).into_iter() }
        .map(|files| files.entity_id())
        .collect();

    let opened = open_places(&workspace, ids[1], cx);
    assert_eq!(opened.len(), 1);
    assert_eq!(group_panels(&workspace, cx), [ids[0], opened[0], ids[1]]);
    assert_eq!(has_focus(&workspace, cx), Some(opened[0]));
    let after = widths(&workspace, cx);
    let near = |a: f32, b: f32| (a - b).abs() < 2.0;
    assert!(near(after[0], before[0]), "{before:?} to {after:?}");
    assert!(near(after[1], 200.0), "{after:?}");
    assert!(near(after[1] + after[2], before[1]), "{after:?}");

    click_place(1, cx);
    let files = file_panels(&workspace, cx);
    wait_until("the file pane went to b", cx, |cx| {
        cwd_of(&files[1], cx) == b
    });
    assert_eq!(cwd_of(&files[0], cx), Path::new("/"), "not fed");
    drop(files);

    // Once more, for it and for one split from it: the same.
    assert_eq!(open_places(&workspace, ids[1], cx), opened);
    cx.dispatch_action(SplitPane(ids[1].into()));
    redraw(cx);
    let split = file_panels(&workspace, cx)[2].entity_id();
    assert_eq!(open_places(&workspace, split, cx), opened);
    for (pane, left) in [(ids[1], 1), (split, 0)] {
        cx.dispatch_action(ClosePanel(pane.into()));
        redraw(cx);
        assert_eq!(places_panels(&workspace, cx).len(), left);
    }
}

/// Above another pane, the two share a split of their own; in a narrow one, it
/// takes a third at most. A pane that goes to no folder gets none.
#[gpui::test]
fn a_places_pane_opens_in_the_room_there_is(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "vertical"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ preview = {} }] },
        ]
        "#,
    );
    cx.simulate_resize(gpui::size(px(450.0), px(800.0)));
    redraw(cx);
    let panes = group_panels(&workspace, cx);
    let whole = widths(&workspace, cx)[0];
    let said = notice(&workspace, cx);
    assert_eq!(said, None);
    assert_eq!(open_places(&workspace, panes[1], cx), []);
    assert!(notice(&workspace, cx).is_some_and(|said| said.contains("a preview pane")));

    let opened = open_places(&workspace, panes[0], cx);
    assert_eq!(
        group_panels(&workspace, cx),
        [opened[0], panes[0], panes[1]]
    );
    let after = widths(&workspace, cx);
    assert!((after[0] - whole / 3.0).abs() < 2.0, "{after:?}");
    assert!((after[2] - whole).abs() < 1.0, "{after:?}");
}

/// The places pane there is comes out of its hidden group.
#[gpui::test]
fn a_hidden_places_pane_is_shown_rather_than_another_opened(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { name = "side", icon = "folder", hidden = true, tabs = [
            { places = { feeds = [{ dir = ["files"] }] } },
          ] },
          { tabs = [{ files = { name = "files", dir = "/" } }] },
        ]
        "#,
    );
    cx.update(|window, _| window.activate_window());
    let files = file_panels(&workspace, cx)[0].entity_id();
    let there = places_panels(&workspace, cx);
    let node = cx.update(|_, cx| tab_groups(workspace.read(cx).dock.read(cx))[0]);
    let hidden =
        |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).groups.is_hidden(node));
    assert!(hidden(cx));
    assert_eq!(open_places(&workspace, files, cx), there);
    assert!(!hidden(cx));
    assert_eq!(has_focus(&workspace, cx), Some(there[0]));
}
