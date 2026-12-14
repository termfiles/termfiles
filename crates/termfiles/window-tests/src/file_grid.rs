//! A file pane as a grid: as many tiles side by side as fit, the keys that
//! move among them, and the mouse, the search, renaming and drops on tiles.

use super::*;
use crate::file_drops::{Scratch, drag, listed};
use gpui::{Bounds, Pixels};
use termfiles_files_protocol::Arrangement;
use termfiles_ui::actions::files::ToggleGrid;

/// A file pane on `names`, shown as a grid, in a window `width` wide, with
/// as many tiles across as that makes.
fn grid_in<'a>(
    cx: &'a mut TestAppContext,
    test: &str,
    names: &[&str],
    width: f32,
) -> (Entity<FilesPanel>, TempDir, &'a mut VisualTestContext) {
    let mut settings = cx.update(|cx| termfiles_ui::settings::get(cx).clone());
    settings.files.view.arrangement = Arrangement::Grid;
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
    let (panel, dir, cx) = files_in(cx, test, names);
    cx.simulate_resize(gpui::size(px(width), px(500.0)));
    cx.run_until_parked();
    (panel, dir, cx)
}

/// The window's width that four tiles fit in, and not five.
const FOUR_ACROSS: f32 = 500.0;

/// Ten names, in order: `a b c d`, `e f g h`, `i j` at [`FOUR_ACROSS`].
const TEN: [&str; 10] = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];

fn drawn(kind: &str, path: &Path, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(format!("{kind} {}", path.display()).leak())
}

fn tile(dir: &TempDir, name: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    drawn("file-tile", &dir.join(name), cx).unwrap_or_else(|| panic!("{name}'s tile"))
}

/// The name under the cursor, and the names selected.
fn picked(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> (Option<String>, Vec<String>) {
    cx.update(|_, cx| {
        let pane = panel.read(cx).pane.read(cx).state();
        let selected = pane.selected_entries();
        (
            pane.cursor_entry().map(|entry| entry.name.clone()),
            selected.iter().map(|entry| entry.name.clone()).collect(),
        )
    })
}

/// Press `keys`, and say where the cursor is then.
fn after(keys: &str, panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> String {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
    picked(panel, cx).0.expect("a cursor")
}

fn across(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| panel.read(cx).pane.read(cx).across())
}

/// Ctrl+G turns a list into a grid and back, keeping the cursor; the line
/// naming the columns, and the commands for them, are the list's alone.
#[gpui::test]
fn a_pane_turns_into_a_grid_and_back(cx: &mut TestAppContext) {
    let (panel, dir, cx) = files_in(cx, "grid-toggle", &["a", "b", "c"]);
    assert_eq!(after("down", &panel, cx), "b");
    let offered = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let focus = panel.read(cx).focus.clone();
            let sideways = termfiles_ui::actions::files::SelectRight;
            let column = termfiles_ui::actions::files::ToggleSizeColumn;
            (
                window.is_action_available_in(&sideways, &focus),
                window.is_action_available_in(&column, &focus),
            )
        })
    };
    assert_eq!(offered(cx), (false, true));

    cx.simulate_keystrokes("ctrl-g");
    cx.run_until_parked();
    assert!(drawn("file-row", &dir.join("b"), cx).is_none());
    assert!(drawn("file-tile", &dir.join("b"), cx).is_some());
    assert!(cx.debug_bounds("files-column name").is_none());
    assert_eq!(picked(&panel, cx), (Some("b".into()), names(&["b"])));
    assert_eq!(offered(cx), (true, false));

    cx.simulate_keystrokes("ctrl-g");
    cx.run_until_parked();
    assert!(drawn("file-row", &dir.join("b"), cx).is_some());
    assert!(cx.debug_bounds("files-column name").is_some());
    assert_eq!(across(&panel, cx), 1);
}

/// The tiles fill the pane's width, as many side by side as fit, in the
/// order a list has them; another width, another number, in the same frame.
#[gpui::test]
fn as_many_tiles_are_side_by_side_as_fit(cx: &mut TestAppContext) {
    let (panel, dir, cx) = grid_in(cx, "grid-fit", &TEN, FOUR_ACROSS);
    assert_eq!(across(&panel, cx), 4);
    let (a, b, d, e) = (
        tile(&dir, "a", cx),
        tile(&dir, "b", cx),
        tile(&dir, "d", cx),
        tile(&dir, "e", cx),
    );
    assert_eq!((b.left(), b.top()), (a.right(), a.top()), "b beside a");
    assert_eq!((e.left(), e.top()), (a.left(), a.bottom()), "e under a");
    // Each tile's surface is 2 px into it: those at the sides start and end
    // where the header does, 6 px from the pane's.
    assert_eq!(f32::from(a.left()), 4.0);
    assert_eq!(f32::from(d.right()), FOUR_ACROSS - 4.0);

    cx.simulate_resize(gpui::size(px(260.0), px(500.0)));
    cx.run_until_parked();
    assert_eq!(across(&panel, cx), 2);
    assert_eq!(tile(&dir, "c", cx).left(), tile(&dir, "a", cx).left());
    cx.simulate_resize(gpui::size(px(60.0), px(500.0)));
    cx.run_until_parked();
    assert_eq!(across(&panel, cx), 1, "never none");
}

/// Left and right go to the tile beside, on to the next line at an end;
/// up and down keep to the column, and go to the last tile where a short
/// last line has none in it.
#[gpui::test]
fn the_arrows_move_both_ways_in_a_grid(cx: &mut TestAppContext) {
    let (panel, _dir, cx) = grid_in(cx, "grid-arrows", &TEN, FOUR_ACROSS);
    assert_eq!(after("right", &panel, cx), "b");
    assert_eq!(after("down", &panel, cx), "f");
    assert_eq!(after("left", &panel, cx), "e");
    assert_eq!(after("left", &panel, cx), "d", "the end of the line before");
    assert_eq!(after("down down", &panel, cx), "j", "none under h");
    assert_eq!(after("down", &panel, cx), "b", "round to the top");
    assert_eq!(after("up", &panel, cx), "j");
    assert_eq!(after("ctrl-home", &panel, cx), "a");
    assert_eq!(after("ctrl-end", &panel, cx), "j");
}

/// Shift with the arrows selects from where it started to the cursor, in
/// the order shown, stopping at the first line and the last.
#[gpui::test]
fn shift_selects_along_and_down_a_grid(cx: &mut TestAppContext) {
    let (panel, _dir, cx) = grid_in(cx, "grid-shift", &TEN, FOUR_ACROSS);
    cx.simulate_keystrokes("right shift-right shift-down");
    let (cursor, selected) = picked(&panel, cx);
    assert_eq!(cursor.as_deref(), Some("g"));
    assert_eq!(selected, names(&["b", "c", "d", "e", "f", "g"]));
    cx.simulate_keystrokes("shift-up shift-up shift-left");
    assert_eq!(picked(&panel, cx), (Some("b".into()), names(&["b"])));
}

/// With vim's keys there is no grid: not by the settings, the key, the
/// palette or a layout, so `h` and `l` always go up and into a directory.
#[gpui::test]
fn vim_keys_leave_a_pane_a_list(cx: &mut TestAppContext) {
    let mut settings = termfiles_ui::settings::Settings::default();
    settings.files.vim_keys = true;
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
    let (panel, dir, cx) = grid_in(cx, "grid-vim", &["a/", "b"], FOUR_ACROSS);
    let is_list = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        !cx.update(|_, cx| panel.read(cx).is_grid(cx))
            && drawn("file-row", &dir.join("b"), cx).is_some()
            && drawn("file-tile", &dir.join("b"), cx).is_none()
    };
    assert!(is_list(cx), "whatever the settings hold");
    cx.simulate_keystrokes("ctrl-g");
    assert!(is_list(cx), "by its key");
    assert!(
        !cx.update(|window, cx| window.is_action_available(&ToggleGrid, cx)),
        "so the palette leaves it out"
    );
    // As a layout's `view = "grid"` asks.
    cx.update(|_, cx| {
        panel.update(cx, |files, cx| {
            files.change_view(cx, |view| view.arrangement = Arrangement::Grid)
        })
    });
    assert!(is_list(cx), "by a layout");

    cx.simulate_keystrokes("l");
    cx.run_until_parked();
    assert_eq!(cwd_of(&panel, cx), dir.join("a"));
    cx.simulate_keystrokes("h");
    cx.run_until_parked();
    assert_eq!(cwd_of(&panel, cx), dir.to_path_buf());
}

/// With `empty-cursor`, a click past the last tile of a short line, or
/// below the lines, takes the cursor off, and an arrow puts it on an end.
#[gpui::test]
fn an_empty_cursor_is_taken_off_beside_the_tiles(cx: &mut TestAppContext) {
    let mut settings = termfiles_ui::settings::Settings::default();
    settings.files.empty_cursor = true;
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
    let (panel, dir, cx) = grid_in(cx, "grid-empty", &TEN, FOUR_ACROSS);
    assert_eq!(picked(&panel, cx), (None, vec![]));
    assert_eq!(after("right", &panel, cx), "a");
    cx.simulate_keystrokes("escape");
    assert_eq!(after("up", &panel, cx), "j");

    let j = tile(&dir, "j", cx);
    let beside = gpui::point(j.right() + px(40.0), j.center().y);
    cx.simulate_click(beside, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(picked(&panel, cx), (None, vec![]));
    cx.simulate_click(j.center(), Modifiers::none());
    cx.simulate_click(
        gpui::point(j.center().x, j.bottom() + px(30.0)),
        Modifiers::none(),
    );
    cx.run_until_parked();
    assert_eq!(picked(&panel, cx), (None, vec![]), "below them too");
}

/// A tile takes the mouse as a row does: a click picks it, Ctrl adds one,
/// Shift selects up to one, and a double click opens it.
#[gpui::test]
fn tiles_are_picked_and_opened_by_clicks(cx: &mut TestAppContext) {
    let (panel, dir, cx) = grid_in(
        cx,
        "grid-clicks",
        &["sub/", "a", "b", "c", "d", "e"],
        FOUR_ACROSS,
    );
    let click = |name: &str, held: Modifiers, cx: &mut VisualTestContext| {
        let at = tile(&dir, name, cx).center();
        cx.simulate_click(at, held);
        cx.run_until_parked();
    };
    click("a", Modifiers::none(), cx);
    click("c", Modifiers::control(), cx);
    assert_eq!(picked(&panel, cx), (Some("c".into()), names(&["a", "c"])));
    click("e", Modifiers::shift(), cx);
    assert_eq!(picked(&panel, cx).1, names(&["c", "d", "e"]));

    let at = tile(&dir, "sub", cx).center();
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
    });
    cx.run_until_parked();
    assert_eq!(cwd_of(&panel, cx), dir.join("sub"));
}

/// A large directory draws only the lines in view, and the cursor is
/// scrolled to wherever a key takes it, and stays in view when the pane's
/// width changes the lines or the grid becomes a list.
#[gpui::test]
fn only_the_lines_in_view_are_drawn_and_the_cursor_among_them(cx: &mut TestAppContext) {
    let files: Vec<String> = (0..2000).map(|n| format!("file-{n:04}")).collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let (panel, dir, cx) = grid_in(cx, "grid-many", &files, FOUR_ACROSS);
    let is_drawn =
        |name: &str, cx: &mut VisualTestContext| drawn("file-tile", &dir.join(name), cx).is_some();
    assert!(is_drawn("file-0000", cx));
    assert!(!is_drawn("file-0100", cx) && !is_drawn("file-1999", cx));

    // A page is the lines in view, in the same column.
    let page = cx.update(|_, cx| panel.read(cx).pane.read(cx).page_lines());
    assert!((2..10).contains(&page), "{page} lines");
    let line_under = format!("file-{:04}", 1 + page * 4);
    assert_eq!(after("right pagedown", &panel, cx), line_under);

    assert_eq!(after("ctrl-end", &panel, cx), "file-1999");
    assert!(is_drawn("file-1999", cx) && !is_drawn("file-0000", cx));
    assert_eq!(after("pageup pageup pageup up up up", &panel, cx).len(), 9);
    let cursor = picked(&panel, cx).0.expect("a cursor");
    assert!(is_drawn(&cursor, cx));

    cx.simulate_resize(gpui::size(px(260.0), px(500.0)));
    cx.run_until_parked();
    assert_eq!(across(&panel, cx), 2);
    assert!(is_drawn(&cursor, cx), "still in view, two across");
    cx.dispatch_action(ToggleGrid);
    cx.run_until_parked();
    let row = drawn("file-row", &dir.join(&cursor), cx);
    assert!(row.is_some(), "and as a row");
}

/// The search narrows the tiles, and its field keeps the keys that move
/// its caret; hidden names and the order are a grid's as they are a list's.
#[gpui::test]
fn the_search_the_order_and_hidden_names_go_for_a_grid(cx: &mut TestAppContext) {
    let (panel, dir, cx) = grid_in(
        cx,
        "grid-search",
        &[".hidden", "one", "other", "two"],
        FOUR_ACROSS,
    );
    cx.simulate_keystrokes("o left t");
    cx.run_until_parked();
    assert_eq!(shown(&panel, cx), (names(&["two"]), true), "`to` typed");
    assert!(drawn("file-tile", &dir.join("one"), cx).is_none());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(picked(&panel, cx).0.as_deref(), Some("two"));

    cx.dispatch_action(termfiles_ui::actions::files::ToggleHidden);
    cx.dispatch_action(termfiles_ui::actions::files::SortByName);
    cx.run_until_parked();
    assert_eq!(
        shown(&panel, cx).0,
        names(&["two", "other", "one", ".hidden"])
    );
    assert!(tile(&dir, "two", cx).left() < tile(&dir, "other", cx).left());
}

/// F2 puts the field in the tile, over the name, and Enter renames.
#[gpui::test]
fn a_name_is_typed_in_its_tile(cx: &mut TestAppContext) {
    let dir = Scratch::new("grid-rename");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let files = files_on(&workspace, &dir.path("a"), cx);
    cx.update(|window, cx| {
        files.update(cx, |files, cx| {
            files.focus.focus(window, cx);
            files.change_view(cx, |view| view.arrangement = Arrangement::Grid);
        })
    });
    cx.run_until_parked();
    let name = drawn("file-name", &dir.path("a/note"), cx).expect("the name");
    cx.simulate_keystrokes("f2");
    redraw(cx);
    let field = cx.debug_bounds("rename-field").expect("the field");
    let tile = drawn("file-tile", &dir.path("a/note"), cx).expect("the tile");
    assert_eq!(field.top(), name.top(), "where the name was");
    assert!(tile.contains(&field.origin) && field.right() <= tile.right());

    cx.simulate_input("memo");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(listed(&workspace, &dir.path("a"), cx), ["memo"]);
}

/// A tile is dragged as a row is, and a directory's takes a drop into it;
/// the space around the tiles is the directory shown.
#[gpui::test]
fn files_are_dragged_from_tiles_and_into_them(cx: &mut TestAppContext) {
    let dir = Scratch::new("grid-drop");
    std::fs::write(dir.path("a/other"), "").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    for pane in ["a", "b"] {
        let files = files_on(&workspace, &dir.path(pane), cx);
        files.update(cx, |files, cx| {
            files.change_view(cx, |view| view.arrangement = Arrangement::Grid)
        });
    }
    cx.run_until_parked();

    drag(
        format!("file-tile {}", dir.path("a/note").display()),
        format!("file-tile {}", dir.path("b/sub").display()),
        Modifiers::none(),
        cx,
    );
    assert!(dir.path("b/sub/note").exists(), "into the tile's directory");

    let from = drawn("file-tile", &dir.path("a/other"), cx).expect("a tile");
    let sub = drawn("file-tile", &dir.path("b/sub"), cx).expect("a tile");
    let below = gpui::point(sub.center().x, sub.bottom() + px(40.0));
    drag_and_release(cx, from.center(), below, Modifiers::none());
    assert_eq!(listed(&workspace, &dir.path("b"), cx), ["sub", "other"]);
}

/// A name too long for its tile's two lines is told whole by a tooltip.
#[gpui::test]
fn a_name_cut_short_is_whole_in_a_tooltip(cx: &mut TestAppContext) {
    let long = format!("{}.tar.gz", "a-long-name-".repeat(8));
    let (_panel, dir, cx) = grid_in(cx, "grid-names", &["short", &long], FOUR_ACROSS);
    let wait_over = |name: &str, cx: &mut VisualTestContext| {
        let at = tile(&dir, name, cx).center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(2));
        redraw(cx);
        cx.debug_bounds("file-whole-name").is_some()
    };
    assert!(!wait_over("short", cx));
    assert!(wait_over(&long, cx));
}

/// Two long directories in one, `two` the last of its entries: a pane far
/// down one has the other's cursor out of view unless it scrolls to it.
fn long_dirs(dir: &TempDir) {
    for n in 0..300 {
        std::fs::create_dir_all(dir.join(format!("dir-{n:03}"))).unwrap();
        std::fs::create_dir_all(dir.join(format!("dir-250/sub-{n:03}"))).unwrap();
    }
}

/// Moving to a directory shows the entry its cursor lands on: the one come
/// out of, far down, or the first. Read again, it stays where it was
/// scrolled, away from the cursor. The same in a list and in a grid.
#[gpui::test]
fn moving_to_a_directory_scrolls_to_its_cursor(cx: &mut TestAppContext) {
    let (panel, dir, cx) = files_in(cx, "reveal", &[]);
    long_dirs(&dir);
    cx.simulate_resize(gpui::size(px(FOUR_ACROSS), px(500.0)));
    let (up, down) = (dir.to_path_buf(), dir.join("dir-250"));
    for kind in ["file-row", "file-tile"] {
        let is_drawn = |path: PathBuf, cx: &mut VisualTestContext| drawn(kind, &path, cx).is_some();
        cx.update(|_, cx| panel.update(cx, |panel, cx| panel.reload(cx)));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-home");
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.send(
                    termfiles_files_protocol::Command::PutCursorOn("dir-250".into()),
                    cx,
                )
            })
        });
        cx.run_until_parked();
        assert!(is_drawn(up.join("dir-250"), cx), "{kind}");

        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(cwd_of(&panel, cx), down);
        assert!(is_drawn(down.join("sub-000"), cx), "{kind}: the top");

        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        assert_eq!(picked(&panel, cx).0.as_deref(), Some("dir-250"));
        assert!(is_drawn(up.join("dir-250"), cx), "{kind}: come out of");

        // As the wheel does, and then a change on disk.
        cx.update(|_, cx| {
            let pane = panel.read(cx).pane.read(cx);
            pane.scroll().scroll_to_item(0, gpui::ScrollStrategy::Top);
            panel.update(cx, |panel, cx| panel.reload(cx));
        });
        redraw(cx);
        assert!(is_drawn(up.join("dir-000"), cx), "{kind}: left scrolled");
        assert!(!is_drawn(up.join("dir-250"), cx), "{kind}");
        cx.dispatch_action(ToggleGrid);
        cx.run_until_parked();
    }
}

/// With `empty-cursor`, a directory gone into starts at its top, though its
/// cursor is on nothing to scroll to.
#[gpui::test]
fn a_directory_with_an_empty_cursor_starts_at_its_top(cx: &mut TestAppContext) {
    let mut settings = termfiles_ui::settings::Settings::default();
    settings.files.empty_cursor = true;
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
    let (panel, dir, cx) = files_in(cx, "reveal-empty", &[]);
    long_dirs(&dir);
    cx.update(|_, cx| panel.update(cx, |panel, cx| panel.reload(cx)));
    cx.run_until_parked();
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    let down = dir.join("dir-250");
    cx.update(|_, cx| panel.update(cx, |panel, cx| panel.navigate_to(down.clone(), cx)));
    cx.run_until_parked();
    assert_eq!(picked(&panel, cx).0, None);
    assert!(drawn("file-row", &down.join("sub-000"), cx).is_some());
}
