//! A file pane as columns: the folders it is in and the one under the cursor
//! beside its listing, the keys that go from one to the next, and clicks and
//! drops on another column.

use super::*;
use crate::file_drops::{Scratch, listed};
use gpui::{Bounds, Pixels, Point};
use termfiles_files_protocol::Arrangement;
use termfiles_ui::actions::files::TogglePreviewColumn;

/// A file pane on `src` in `docs/{a, b}`, `src/{lib/{deep/x, y}, main}` and
/// `note`, shown as columns, in a window `width` wide.
fn columns_in<'a>(
    cx: &'a mut TestAppContext,
    test: &str,
    width: f32,
) -> (Entity<FilesPanel>, TempDir, &'a mut VisualTestContext) {
    let mut settings = cx.update(|cx| termfiles_ui::settings::get(cx).clone());
    settings.files.view.arrangement = Arrangement::Columns;
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
    let made = ["docs/", "src/lib/deep/", "note"];
    let (panel, dir, cx) = files_in(cx, &format!("columns-{test}"), &made);
    for file in [
        "docs/a",
        "docs/b",
        "src/lib/deep/x",
        "src/lib/y",
        "src/main",
    ] {
        std::fs::write(dir.join(file), "").unwrap();
    }
    cx.simulate_resize(gpui::size(px(width), px(500.0)));
    let src = dir.join("src");
    cx.update(|_, cx| panel.update(cx, |panel, cx| panel.navigate_to(src, cx)));
    cx.run_until_parked();
    glide(cx);
    (panel, dir, cx)
}

/// Room for every column, however deep the scratch directory is.
const WIDE: f32 = 3000.0;

/// Room for two, and some of a third.
const NARROW: f32 = 500.0;

fn drawn(kind: &str, path: &Path, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(format!("{kind} {}", path.display()).leak())
}

/// The row of `path` in a column beside the listing.
fn beside(path: &Path, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    let path_shown = path.display();
    drawn("level-row", path, cx).unwrap_or_else(|| panic!("{path_shown}'s row"))
}

/// Where the pane is, and the name under its cursor.
fn at(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> (PathBuf, String) {
    cx.run_until_parked();
    cx.update(|_, cx| {
        let state = panel.read(cx).pane.read(cx).state();
        let name = state.cursor_entry().map(|entry| entry.name.clone());
        (state.cwd.clone(), name.unwrap_or_default())
    })
}

/// Press and release the left button at `at`, the `count`th time in a row.
fn press(at: Point<Pixels>, count: usize, cx: &mut VisualTestContext) {
    let (button, modifiers) = (MouseButton::Left, Modifiers::none());
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button,
        modifiers,
        click_count: count,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        button,
        modifiers,
        click_count: count,
    });
    cx.run_until_parked();
}

/// Draw the frames of a glide, till there are no more; how many there were.
fn glide(cx: &mut VisualTestContext) -> usize {
    let frame = std::time::Duration::from_millis(16);
    (0..100)
        .take_while(|_| {
            cx.executor().advance_clock(frame);
            let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
            asked > 0
        })
        .count()
}

/// Ctrl+Shift+G turns a list into columns and back, and Ctrl+G columns into a
/// grid; the commands for a list's sizes and times are the list's alone.
#[gpui::test]
fn a_pane_turns_into_columns_and_back(cx: &mut TestAppContext) {
    let (panel, dir, cx) = files_in(cx, "columns-toggle", &["sub/", "a"]);
    let shown = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            let sizes = termfiles_ui::actions::files::ToggleSizeColumn;
            let focus = panel.read(cx).focus.clone();
            (
                panel.read(cx).view_options(cx).arrangement,
                window.is_action_available_in(&sizes, &focus),
            )
        })
    };
    assert_eq!(shown(cx), (Arrangement::List, true));
    cx.simulate_keystrokes("ctrl-shift-g");
    assert_eq!(shown(cx), (Arrangement::Columns, false));
    assert!(drawn("level-row", &dir, cx).is_some(), "the way here");
    assert!(cx.debug_bounds("files-column name").is_none());
    cx.simulate_keystrokes("ctrl-shift-g");
    assert_eq!(shown(cx), (Arrangement::List, true));
    assert!(drawn("level-row", &dir, cx).is_none());
    cx.simulate_keystrokes("ctrl-shift-g ctrl-g");
    assert_eq!(shown(cx).0, Arrangement::Grid);
}

/// The folder the listing is in is to its left, and the one under the cursor to
/// its right, which goes as the cursor moves to a file.
#[gpui::test]
fn the_folders_above_and_below_are_beside_the_listing(cx: &mut TestAppContext) {
    let (_panel, dir, cx) = columns_in(cx, "beside", WIDE);
    let listing = drawn("file-row", &dir.join("src/lib"), cx).expect("in the listing");
    assert!(beside(&dir.join("note"), cx).right() < listing.left());
    assert!(beside(&dir.join("src/lib/y"), cx).left() > listing.right());
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert!(drawn("level-row", &dir.join("src/lib/y"), cx).is_none());
    let after = drawn("file-row", &dir.join("src/lib"), cx).expect("in the listing");
    assert_eq!(after, listing, "nothing has moved");
}

/// Right goes into the folder under the cursor and leaves a file alone; left
/// goes back to the folder it is in, on the one come out of.
#[gpui::test]
fn left_and_right_go_from_column_to_column(cx: &mut TestAppContext) {
    let (panel, dir, cx) = columns_in(cx, "arrows", WIDE);
    let src = dir.join("src");
    assert_eq!(at(&panel, cx), (src.clone(), "lib".into()));
    cx.simulate_keystrokes("right down");
    assert_eq!(at(&panel, cx), (src.join("lib"), "y".into()));
    cx.simulate_keystrokes("right");
    assert_eq!(at(&panel, cx), (src.join("lib"), "y".into()));
    cx.simulate_keystrokes("left");
    assert_eq!(at(&panel, cx), (src, "lib".into()));
    cx.simulate_keystrokes("left");
    assert_eq!(at(&panel, cx), (dir.to_path_buf(), "src".into()));
}

/// vim's `h` and `l` do the same, columns not needing them to go sideways.
#[gpui::test]
fn vim_keys_go_from_column_to_column(cx: &mut TestAppContext) {
    let mut settings = termfiles_ui::settings::Settings::default();
    settings.files.vim_keys = true;
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
    let (panel, dir, cx) = columns_in(cx, "vim", WIDE);
    assert!(drawn("level-row", &dir.join("note"), cx).is_some());
    cx.simulate_keystrokes("l");
    assert_eq!(at(&panel, cx), (dir.join("src/lib"), "deep".into()));
    cx.simulate_keystrokes("h h");
    assert_eq!(at(&panel, cx), (dir.to_path_buf(), "src".into()));
}

/// A click on a row of another column goes there, its cursor on that row; one
/// below its rows goes there alone.
#[gpui::test]
fn a_click_goes_to_another_column(cx: &mut TestAppContext) {
    let (panel, dir, cx) = columns_in(cx, "click", WIDE);
    press(beside(&dir.join("src/lib/y"), cx).center(), 1, cx);
    assert_eq!(at(&panel, cx), (dir.join("src/lib"), "y".into()));
    press(beside(&dir.join("note"), cx).center(), 1, cx);
    assert_eq!(at(&panel, cx), (dir.to_path_buf(), "note".into()));

    let docs = drawn("file-row", &dir.join("docs"), cx).expect("a row");
    press(docs.center(), 1, cx);
    let docs = drawn("files-level", &dir.join("docs"), cx).expect("docs' column");
    press(docs.bottom_right() - gpui::point(px(20.0), px(20.0)), 1, cx);
    assert_eq!(at(&panel, cx), (dir.join("docs"), "a".into()));
}

/// The listing's column and the next are scrolled into view; a double click on
/// a folder goes into it even though its first click has scrolled them.
#[gpui::test]
fn the_columns_scroll_to_the_listing(cx: &mut TestAppContext) {
    let (panel, dir, cx) = columns_in(cx, "scroll", NARROW);
    let in_view = |row: Bounds<Pixels>| row.left() >= px(0.0) && row.right() <= px(NARROW);
    let listed = drawn("file-row", &dir.join("src/lib"), cx).expect("a row");
    let deep = dir.join("src/lib/deep");
    let clicked = beside(&deep, cx);
    assert!(in_view(listed) && in_view(clicked));

    press(clicked.center(), 1, cx);
    assert_eq!(at(&panel, cx), (dir.join("src/lib"), "deep".into()));
    let begun = drawn("file-row", &deep, cx).expect("a row");
    assert_eq!(begun, clicked, "not jumped there");
    assert!((5..60).contains(&glide(cx)));
    let moved = drawn("file-row", &deep, cx).expect("a row");
    assert!(in_view(moved) && !moved.contains(&clicked.center()));
    press(clicked.center(), 2, cx);
    assert_eq!(at(&panel, cx), (deep, "x".into()));

    // Back, what is closed stays until it is out of view.
    glide(cx);
    let x = dir.join("src/lib/deep/x");
    cx.simulate_keystrokes("left left");
    cx.run_until_parked();
    assert!(drawn("level-row", &x, cx).is_some(), "leaving");
    glide(cx);
    assert!(drawn("level-row", &x, cx).is_none());
    assert!(in_view(
        drawn("file-row", &dir.join("src/lib"), cx).expect("a row")
    ));
    cx.simulate_keystrokes("right right");
    glide(cx);

    // Another width keeps them in view.
    cx.simulate_resize(gpui::size(px(250.0), px(500.0)));
    cx.run_until_parked();
    let row = drawn("file-row", &dir.join("src/lib/deep/x"), cx).expect("a row");
    assert!(row.left() >= px(0.0) && row.right() <= px(250.0));
}

/// The file under the cursor is previewed in the last column, once that is asked
/// for, and nothing is where it is on a folder. The other columns stay put as the
/// cursor goes from one to the other.
#[gpui::test]
fn the_file_under_the_cursor_is_previewed(cx: &mut TestAppContext) {
    let (panel, dir, cx) = columns_in(cx, "preview", 700.0);
    let previewed = |cx: &mut VisualTestContext| {
        glide(cx);
        cx.update(|_, cx| {
            let pane = panel.read(cx).previewed()?.read(cx);
            assert_eq!(pane.shown().is_some(), pane.content().is_some(), "read");
            pane.shown().map(Path::to_path_buf)
        })
    };
    let column = |cx: &mut VisualTestContext| cx.debug_bounds("files-column-preview");
    let main = dir.join("src/main");
    cx.simulate_keystrokes("down");
    assert_eq!(previewed(cx), None, "not asked for");

    cx.dispatch_action(TogglePreviewColumn);
    assert_eq!(previewed(cx), Some(main.clone()));
    let (row, shown) = (drawn("file-row", &main, cx), column(cx).expect("drawn"));
    let row = row.expect("a row");
    assert!(shown.left() >= row.right() && shown.size.width >= px(350.0));
    assert!(shown.right() <= px(700.0));

    cx.simulate_keystrokes("up");
    assert_eq!(previewed(cx), None, "a folder");
    assert!(column(cx).is_none());
    assert_eq!(drawn("file-row", &main, cx), Some(row), "in its place");

    // In a pane wider than the columns, it takes the rest.
    cx.simulate_keystrokes("down");
    cx.simulate_resize(gpui::size(px(WIDE), px(500.0)));
    assert_eq!(previewed(cx), Some(main));
    assert_eq!(column(cx).expect("drawn").right(), px(WIDE));

    cx.dispatch_action(TogglePreviewColumn);
    assert_eq!(previewed(cx), None);
    // Nor in a list, whatever is asked for in columns.
    cx.dispatch_action(TogglePreviewColumn);
    assert!(previewed(cx).is_some());
    cx.simulate_keystrokes("ctrl-shift-g");
    assert_eq!(previewed(cx), None);
}

/// What is dragged from one column is dropped into another's folder, or into the
/// folder of the row it is dropped on.
#[gpui::test]
fn files_are_dragged_from_column_to_column(cx: &mut TestAppContext) {
    let dir = Scratch::new("columns");
    std::fs::write(dir.path("b/other"), "").unwrap();
    let mut settings = cx.update(|cx| termfiles_ui::settings::get(cx).clone());
    settings.files.view.arrangement = Arrangement::Columns;
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
    let text = format!(
        "version = 1\n[root]\ntabs = [{{ files = {{ dir = \"{}\" }} }}]\n",
        dir.path("b").display()
    );
    let (workspace, _, cx) = workspace_from(cx, &text);
    cx.simulate_resize(gpui::size(px(WIDE), px(500.0)));
    cx.run_until_parked();

    // From the listing onto a folder in the column to its left.
    let from = drawn("file-row", &dir.path("b/other"), cx).expect("a row");
    let to = beside(&dir.path("a"), cx);
    drag_and_release(cx, from.center(), to.center(), Modifiers::none());
    assert!(dir.path("a/other").exists());
    assert_eq!(listed(&workspace, &dir.path("b"), cx), ["sub"], "gone");

    // From there into the folder under the cursor, beside its rows.
    let from = beside(&dir.path("a"), cx);
    let to = drawn("files-level", &dir.path("b/sub"), cx).expect("sub's column");
    drag_and_release(cx, from.center(), to.center(), Modifiers::none());
    assert!(dir.path("b/sub/a/other").exists());
}

/// A folder that cannot be read says so in its own column, the others there to
/// leave by.
#[gpui::test]
fn a_folder_that_cannot_be_read_leaves_the_others(cx: &mut TestAppContext) {
    let (panel, dir, cx) = columns_in(cx, "unreadable", WIDE);
    let gone = dir.join("gone");
    cx.update(|_, cx| panel.update(cx, |panel, cx| panel.navigate_to(gone, cx)));
    cx.run_until_parked();
    press(beside(&dir.join("note"), cx).center(), 1, cx);
    assert_eq!(at(&panel, cx), (dir.to_path_buf(), "note".into()));
}
