//! The address bar: crumbs that go to each directory on the way, the folders
//! listed under the `>` after one, and the path typed in their place.

use super::file_drops::{focus_pane, notice};
use super::*;

/// A pane on `a/b` of a fresh directory, which has `a/b/inner`, `a/beside`
/// and a hidden `a/.hid` too, and a file `a/note`.
fn set_up<'a>(
    cx: &'a mut TestAppContext,
    test: &str,
) -> (
    Entity<Workspace>,
    Entity<FilesPanel>,
    TempDir,
    &'a mut VisualTestContext,
) {
    let dir = TempDir::new(&format!("address-{test}"));
    for folder in ["a/b/inner", "a/beside", "a/.hid"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
    }
    std::fs::write(dir.join("a/note"), "").unwrap();
    let layout = format!(
        "version = 1\n[root]\ntabs = [{{ files = {{ dir = \"{}\" }} }}]",
        dir.join("a/b").display()
    );
    let (workspace, _, cx) = workspace_from(cx, &layout);
    cx.run_until_parked();
    let files = file_panels(&workspace, cx).remove(0);
    focus_pane(&workspace, &dir.join("a/b"), cx);
    // Again, with the bar's width known.
    redraw(cx);
    (workspace, files, dir, cx)
}

fn at(selector: String, cx: &mut VisualTestContext) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.debug_bounds(selector.leak())
}

fn click(selector: String, cx: &mut VisualTestContext) {
    let bounds = at(selector.clone(), cx).unwrap_or_else(|| panic!("no {selector}"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    redraw(cx);
}

fn crumb(path: &Path) -> String {
    format!("crumb {}", path.display())
}

/// The `>` after the crumb of `path`.
fn after(path: &Path) -> String {
    format!("after {}", path.display())
}

fn listed(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> Option<Vec<String>> {
    cx.update(|_, cx| files.read(cx).listed_places(cx))
}

fn typed(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| files.read(cx).path_typed(cx))
}

fn is_focused(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| files.read(cx).focus.is_focused(window))
}

/// The middle of the bar's far end, beside the crumbs.
fn beside_crumbs(cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
    let bar = at("address-bar".into(), cx).expect("the bar");
    gpui::point(bar.right() - px(6.0), bar.center().y)
}

/// A click on a crumb goes to its directory, with no list.
#[gpui::test]
fn a_crumb_goes_to_its_directory(cx: &mut TestAppContext) {
    let (_workspace, files, dir, cx) = set_up(cx, "crumb");
    let a = at(crumb(&dir.join("a")), cx).unwrap().center();
    click(crumb(&dir.join("a")), cx);
    assert_eq!(cwd_of(&files, cx), dir.join("a"));
    assert_eq!(listed(&files, cx), None);
    assert!(is_focused(&files, cx));

    // The one of the directory shown leaves it, twice too.
    for click_count in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent {
            position: a,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: a,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count,
        });
    }
    redraw(cx);
    assert_eq!(cwd_of(&files, cx), dir.join("a"));
    assert_eq!(typed(&files, cx), None, "only beside the crumbs");
}

/// The `>` after a crumb lists the folders in its directory, and one
/// clicked is gone to. None is after the directory shown.
#[gpui::test]
fn the_mark_after_a_crumb_lists_its_folders(cx: &mut TestAppContext) {
    let (_workspace, files, dir, cx) = set_up(cx, "after");
    assert!(at(after(&dir.join("a/b")), cx).is_none());
    click(after(&dir.join("a")), cx);
    assert_eq!(
        listed(&files, cx).unwrap(),
        ["b", "beside"],
        "no file, and none hidden"
    );
    assert_eq!(cwd_of(&files, cx), dir.join("a/b"), "nowhere yet");

    click(format!("place {}", dir.join("a/beside").display()), cx);
    assert_eq!(cwd_of(&files, cx), dir.join("a/beside"));
    assert_eq!(listed(&files, cx), None, "closed");
    assert!(is_focused(&files, cx), "the listing has focus again");
}

/// By keys: the list starts on the folder the pane is in, the arrows go to
/// its neighbours, typing narrows, and Escape closes it, with the pane's own
/// keys out meanwhile.
#[gpui::test]
fn a_list_is_gone_about_by_keys(cx: &mut TestAppContext) {
    let (_workspace, files, dir, cx) = set_up(cx, "keys");
    click(after(&dir.join("a")), cx);
    cx.simulate_keystrokes("backspace");
    redraw(cx);
    assert_eq!(cwd_of(&files, cx), dir.join("a/b"), "not up to the parent");
    cx.simulate_keystrokes("down enter");
    redraw(cx);
    assert_eq!(cwd_of(&files, cx), dir.join("a/beside"));

    click(after(&dir.join("a")), cx);
    cx.simulate_input("bes");
    redraw(cx);
    assert_eq!(listed(&files, cx).unwrap(), ["beside"]);
    cx.simulate_keystrokes("escape");
    redraw(cx);
    assert_eq!(listed(&files, cx), None);
    assert!(is_focused(&files, cx));
    assert_eq!(cwd_of(&files, cx), dir.join("a/beside"));
}

/// The hidden folders are listed where the pane shows them.
#[gpui::test]
fn hidden_folders_are_listed_as_the_pane_does(cx: &mut TestAppContext) {
    let (_workspace, files, dir, cx) = set_up(cx, "hidden");
    cx.simulate_keystrokes("ctrl-h");
    click(after(&dir.join("a")), cx);
    assert_eq!(listed(&files, cx).unwrap(), [".hid", "b", "beside"]);
}

/// A double click beside the crumbs puts the path there to type, Enter
/// goes to it, and Escape leaves the pane where it is.
#[gpui::test]
fn a_path_is_typed_in_place_of_the_crumbs(cx: &mut TestAppContext) {
    let (workspace, files, dir, cx) = set_up(cx, "type");
    let beside = beside_crumbs(cx);
    cx.simulate_click(beside, Modifiers::none());
    redraw(cx);
    assert_eq!(typed(&files, cx), None, "one click does nothing");
    for count in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent {
            position: beside,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: count,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: beside,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: count,
        });
    }
    redraw(cx);
    let here = dir.join("a/b").display().to_string();
    assert_eq!(typed(&files, cx), Some(here), "the path, to change");

    // All of it selected, so typing replaces it.
    cx.simulate_input(&dir.join("a/none").display().to_string());
    cx.simulate_keystrokes("enter");
    redraw(cx);
    assert!(typed(&files, cx).is_some(), "kept, to correct");
    let said = notice(&workspace, cx).expect("said");
    assert!(said.contains("there is no file or folder at"), "{said}");
    assert_eq!(cwd_of(&files, cx), dir.join("a/b"));

    // Another window in front, to copy a path from, leaves it too.
    cx.deactivate_window();
    redraw(cx);
    assert!(typed(&files, cx).is_some());
    cx.update(|window, _| window.activate_window());
    redraw(cx);

    cx.simulate_keystrokes("escape");
    redraw(cx);
    assert_eq!(typed(&files, cx), None);
    assert!(is_focused(&files, cx));

    // A relative path, and a file, shown in its folder.
    cx.simulate_keystrokes("ctrl-l");
    cx.simulate_input("../beside");
    cx.simulate_keystrokes("enter");
    redraw(cx);
    assert_eq!(cwd_of(&files, cx), dir.join("a/beside"));
    assert!(is_focused(&files, cx));
    cx.simulate_keystrokes("ctrl-l");
    cx.simulate_input("../note");
    cx.simulate_keystrokes("enter");
    redraw(cx);
    assert_eq!(cwd_of(&files, cx), dir.join("a"));
    let cursor = cx.update(|_, cx| files.read(cx).cursor_path(cx));
    assert_eq!(cursor, Some(dir.join("a/note")));
}

/// The bar has a menu of its own, rather than the pane's, whose first item
/// edits the path and whose second copies it.
#[gpui::test]
fn the_address_bar_has_its_own_menu(cx: &mut TestAppContext) {
    let (_workspace, files, dir, cx) = set_up(cx, "menu");
    // On a crumb too.
    let on_crumb = at(crumb(&dir.join("a")), cx).unwrap().center();
    for at in [on_crumb, beside_crumbs(cx)] {
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
        redraw(cx);
        cx.simulate_keystrokes("down enter");
        redraw(cx);
        assert!(typed(&files, cx).is_some(), "Edit Path");
        cx.simulate_keystrokes("escape");
        redraw(cx);
    }
    let beside = beside_crumbs(cx);
    cx.simulate_mouse_down(beside, MouseButton::Right, Modifiers::none());
    cx.simulate_mouse_up(beside, MouseButton::Right, Modifiers::none());
    redraw(cx);
    cx.simulate_keystrokes("down down enter");
    redraw(cx);
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, Some(dir.join("a/b").display().to_string()));
}

/// In a narrow bar the first crumbs go behind a `…`, which lists them.
#[gpui::test]
fn crumbs_there_is_no_room_for_are_behind_one(cx: &mut TestAppContext) {
    let (_workspace, files, dir, cx) = set_up(cx, "narrow");
    assert!(at("crumb /".into(), cx).is_some(), "room for all");
    assert!(at("crumb-rest".into(), cx).is_none());
    cx.simulate_resize(size(px(260.0), px(400.0)));
    redraw(cx);
    redraw(cx);
    assert!(at("crumb /".into(), cx).is_none());
    let here = at(crumb(&dir.join("a/b")), cx).expect("the last is kept");
    assert!(here.right() <= at("address-bar".into(), cx).unwrap().right());

    click("crumb-rest".into(), cx);
    assert_eq!(listed(&files, cx).unwrap()[0], "/");
    cx.simulate_keystrokes("down enter");
    redraw(cx);
    assert!(dir.starts_with(cwd_of(&files, cx)), "to one on the way");
}

/// A pane that could not read its directory keeps its bar, to leave by.
#[gpui::test]
fn the_bar_stays_over_an_error(cx: &mut TestAppContext) {
    let (_workspace, files, dir, cx) = set_up(cx, "error");
    std::fs::remove_dir_all(dir.join("a/b")).unwrap();
    cx.update(|_, cx| files.update(cx, |files, cx| files.reload(cx)));
    redraw(cx);
    click(after(&dir.join("a")), cx);
    click(format!("place {}", dir.join("a/beside").display()), cx);
    assert_eq!(cwd_of(&files, cx), dir.join("a/beside"));

    // A list that cannot be read has nothing, and says why.
    std::fs::remove_dir_all(dir.join("a")).unwrap();
    click(after(&dir.join("a")), cx);
    assert_eq!(listed(&files, cx), Some(vec![]));
}
