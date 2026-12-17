//! A file pane's rows as a table: the columns lining up, each shown or
//! left out, their names over them sorting on a click, the right-click
//! menu's Sort By, and scrolling sideways (and not past the edges).

use super::*;

/// A row's time is one line, and starts where every other row's does,
/// however long the name before it: the columns line up as a table's.
#[gpui::test]
fn the_columns_line_up_and_do_not_wrap(cx: &mut TestAppContext) {
    let long = "a-name-long-enough-to-push-whatever-comes-after-it-out-of-line.txt";
    let (_panel, dir, cx) = files_in(cx, "columns", &["a", long]);
    let cell = |name: &str, cx: &mut VisualTestContext| {
        let selector: &'static str = format!("file-time {}", dir.join(name).display()).leak();
        cx.debug_bounds(selector).expect("a time cell")
    };
    let (short, long) = (cell("a", cx), cell(long, cx));
    assert_eq!(short.origin.x, long.origin.x, "the time starts at one x");
    assert_eq!(short.size, long.size);
    // A line of the row's text is under 30 pixels high; two would be over.
    assert!(f32::from(short.size.height) < 30.0, "one line: {short:?}");
}

/// Each column comes and goes in its own pane by its action: the size
/// column left out, the time is still drawn, and the size comes back.
#[gpui::test]
fn a_pane_shows_and_hides_each_column(cx: &mut TestAppContext) {
    let (panel, dir, cx) = files_in(cx, "column-toggles", &["a"]);
    let path = dir.join("a");
    let cell = |kind: &str, cx: &mut VisualTestContext| {
        let selector: &'static str = format!("file-{kind} {}", path.display()).leak();
        cx.debug_bounds(selector)
    };
    assert!(cell("size", cx).is_some() && cell("time", cx).is_some());

    cx.dispatch_action(termfiles_ui::actions::files::ToggleSizeColumn);
    cx.run_until_parked();
    assert!(cell("size", cx).is_none(), "the size left out");
    assert!(cell("time", cx).is_some(), "the time kept");
    cx.dispatch_action(termfiles_ui::actions::files::ToggleModifiedColumn);
    cx.run_until_parked();
    assert!(cell("time", cx).is_none(), "the time left out too");
    let columns = cx.update(|_window, cx| panel.read(cx).view_options(cx).columns);
    assert_eq!(
        columns,
        termfiles_files_protocol::Columns {
            size: false,
            modified: false
        }
    );

    cx.dispatch_action(termfiles_ui::actions::files::ToggleSizeColumn);
    cx.run_until_parked();
    assert!(cell("size", cx).is_some(), "the size back");
}

/// The right-click menu's Sort By sorts this pane: driven by focus,
/// as the menu has no selectors to click. Down from nothing picked reaches
/// Sort By as the eleventh item (Open With…, Open in Preview, the eight on
/// files, then it), Right opens it on Name, and Down Enter picks Size; doing
/// it again turns the order round.
#[gpui::test]
fn the_menu_sorts_the_pane(cx: &mut TestAppContext) {
    let (panel, _dir, cx) = files_in(cx, "menu-sort", &["a", "b"]);
    let sort =
        |cx: &mut VisualTestContext| cx.update(|_window, cx| panel.read(cx).view_options(cx).sort);
    let pick_size = |cx: &mut VisualTestContext| {
        let at = gpui::point(px(100.0), px(60.0));
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
        cx.run_until_parked();
        cx.simulate_keystrokes(
            "down down down down down down down down down down down right down enter",
        );
        cx.run_until_parked();
    };
    assert_eq!(sort(cx).key, termfiles_files_protocol::SortKey::Name);
    pick_size(cx);
    assert_eq!(
        sort(cx),
        termfiles_files_protocol::Sort {
            key: termfiles_files_protocol::SortKey::Size,
            reverse: false
        }
    );
    pick_size(cx);
    assert!(sort(cx).reverse, "the same key again turns it round");
}

/// Sort By's items show the whole of the keys bound to them: with vim's
/// keys, `, n`, `, s` and `, m`, not a `,` alone for each (as the menu's own
/// hints would, drawing a binding's first keystroke only).
#[gpui::test]
fn the_sort_menu_shows_whole_key_sequences(cx: &mut TestAppContext) {
    let mut settings = termfiles_ui::settings::Settings::default();
    settings.files.vim_keys = true;
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
    let (_panel, _dir, cx) = files_in(cx, "menu-keys", &["a"]);
    let at = gpui::point(px(100.0), px(60.0));
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("down down down down down down down down down down down right");
    cx.run_until_parked();
    // The hints are looked up in the frame before, so draw once more.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    for key in ["n", "s", "m"] {
        let selector: &'static str = format!("kbd:{key}").leak();
        assert!(
            cx.debug_bounds(selector).is_some(),
            "`, {key}` is drawn whole, its `{key}` too"
        );
    }
}

/// Where a column's name is drawn over the rows.
fn column_name(key: &str, cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
    let selector: &'static str = format!("files-column {key}").leak();
    cx.debug_bounds(selector).expect("a column's name")
}

/// A click on a column's name sorts by it, and another the other way
/// round; the name sorted by is marked so.
#[gpui::test]
fn clicking_a_column_name_sorts_by_it(cx: &mut TestAppContext) {
    let (panel, dir, cx) = files_in(cx, "column-click", &["a", "b"]);
    std::fs::write(dir.join("a"), "a longer file").unwrap();
    cx.update(|_, cx| panel.update(cx, |panel, cx| panel.reload(cx)));
    cx.run_until_parked();
    let sort =
        |cx: &mut VisualTestContext| cx.update(|_window, cx| panel.read(cx).view_options(cx).sort);
    let click = |key: &str, cx: &mut VisualTestContext| {
        let at = column_name(key, cx).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };

    click("size", cx);
    assert_eq!(sort(cx).key, termfiles_files_protocol::SortKey::Size);
    assert!(!sort(cx).reverse);
    assert_eq!(
        shown(&panel, cx).0,
        names(&["b", "a"]),
        "the empty one first"
    );
    click("size", cx);
    assert!(sort(cx).reverse, "again, the other way round");
    assert_eq!(shown(&panel, cx).0, names(&["a", "b"]));
    click("modified", cx);
    assert_eq!(sort(cx).key, termfiles_files_protocol::SortKey::Modified);
    click("name", cx);
    assert_eq!(sort(cx), termfiles_files_protocol::Sort::default());
}

/// Each column's name sits over its column: the time's starts where the
/// times do, and the size's ends where the sizes do, right-aligned as they
/// are. A column left out loses its name too.
#[gpui::test]
fn column_names_sit_over_their_columns(cx: &mut TestAppContext) {
    let (panel, dir, cx) = files_in(cx, "column-names", &["a"]);
    let path = dir.join("a");
    let cell = |kind: &str, cx: &mut VisualTestContext| {
        let selector: &'static str = format!("file-{kind} {}", path.display()).leak();
        cx.debug_bounds(selector).expect("a cell")
    };
    assert_eq!(column_name("modified", cx).left(), cell("time", cx).left());
    assert_eq!(column_name("size", cx).right(), cell("size", cx).right());
    assert!(column_name("name", cx).left() < cell("size", cx).left());

    cx.dispatch_action(termfiles_ui::actions::files::ToggleSizeColumn);
    cx.run_until_parked();
    assert!(cx.debug_bounds("files-column size").is_none());
    let _ = panel;
}

/// Scrolling past where the list can go moves nothing: not the rows,
/// which stop at their edge, and not the column names over them, which
/// stay over their columns. Tried both ways: sideways where everything
/// fits, and past either end of a list wider than the pane.
#[gpui::test]
fn scrolling_past_the_edge_leaves_the_column_names_over_their_columns(cx: &mut TestAppContext) {
    let long = "w".repeat(250);
    let (_panel, dir, cx) = files_in(cx, "overscroll", &["a", &long]);
    let path = dir.join("a");
    let time = |cx: &mut VisualTestContext| {
        let selector: &'static str = format!("file-time {}", path.display()).leak();
        cx.debug_bounds(selector).expect("a time cell")
    };
    let scroll = |dx: f32, cx: &mut VisualTestContext| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: gpui::point(px(100.0), px(80.0)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(dx), px(0.0))),
            ..Default::default()
        });
        cx.run_until_parked();
    };
    // Past the start: the list is there already.
    let before = time(cx);
    scroll(500.0, cx);
    assert_eq!(time(cx).left(), before.left(), "the rows stay");
    assert_eq!(
        column_name("modified", cx).left(),
        time(cx).left(),
        "so does the name"
    );
    // Past the end.
    for _ in 0..20 {
        scroll(-500.0, cx);
    }
    assert_eq!(
        column_name("modified", cx).left(),
        time(cx).left(),
        "at the end too"
    );
}

/// Where everything fits there is nowhere to scroll sideways to.
#[gpui::test]
fn a_listing_that_fits_does_not_scroll_its_column_names(cx: &mut TestAppContext) {
    let (_panel, dir, cx) = files_in(cx, "no-overscroll", &["a"]);
    let path = dir.join("a");
    let selector: &'static str = format!("file-time {}", path.display()).leak();
    let before = cx.debug_bounds(selector).expect("a time cell");
    for dx in [-300.0, 300.0] {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: gpui::point(px(100.0), px(80.0)),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(dx), px(0.0))),
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds(selector).expect("a time cell"), before);
        assert_eq!(column_name("modified", cx).left(), before.left());
    }
}

/// A name longer than the pane is wide is not cut: the listing grows to
/// hold it, every row with it, and scrolls sideways to show the rest.
#[gpui::test]
fn a_listing_narrower_than_its_longest_name_scrolls_sideways(cx: &mut TestAppContext) {
    let long = "w".repeat(250);
    let (_panel, dir, cx) = files_in(cx, "sideways", &["a", &long]);
    let viewport = cx.update(|window, _| window.viewport_size().width);
    let cell = |name: &str, cx: &mut VisualTestContext| {
        let selector: &'static str = format!("file-time {}", dir.join(name).display()).leak();
        cx.debug_bounds(selector).expect("a time cell")
    };
    let before = cell("a", cx);
    assert_eq!(
        before.origin.x,
        cell(&long, cx).origin.x,
        "still one column"
    );
    assert!(
        before.origin.x > viewport,
        "past the pane's right edge: {before:?}"
    );

    cx.simulate_event(gpui::ScrollWheelEvent {
        position: gpui::point(px(100.0), px(80.0)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(-500.0), px(0.0))),
        ..Default::default()
    });
    cx.run_until_parked();
    let after = cell("a", cx);
    assert!(
        after.origin.x < before.origin.x,
        "scrolled left: {before:?} then {after:?}"
    );
    assert_eq!(
        column_name("modified", cx).left(),
        after.left(),
        "the column's name went with it"
    );
}

/// Every row has its icon before its name, a directory's as a file's, at
/// the same x in each row.
#[gpui::test]
fn each_row_has_an_icon_before_its_name(cx: &mut TestAppContext) {
    let (_panel, dir, cx) = files_in(cx, "icons", &["notes.md", "sub/"]);
    let bounds = |kind: &str, name: &str, cx: &mut VisualTestContext| {
        let selector: &'static str = format!("{kind} {}", dir.join(name).display()).leak();
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("no {kind} for {name}"))
    };
    let (file, sub) = (
        bounds("file-icon", "notes.md", cx),
        bounds("file-icon", "sub", cx),
    );
    assert_eq!(file.origin.x, sub.origin.x, "the icons start at one x");
    assert_eq!(f32::from(file.size.width), 14.0);
    let row = bounds("file-row", "notes.md", cx);
    assert!(file.origin.x > row.origin.x, "{file:?} in {row:?}");
}

/// The icon chosen for any kind of file is one the app's assets have, so
/// none is drawn blank.
#[test]
fn every_file_icon_is_among_the_assets() {
    use gpui::AssetSource as _;
    use termfiles_files_protocol::{Entry, Kind};
    let names = [
        "x", ".hidden", "x.png", "x.mp4", "x.mp3", "x.zip", "x.rs", "x.json", "x.csv", "x.md",
    ];
    let entries = names.iter().map(|name| (*name, Kind::File)).chain([
        ("d", Kind::Directory),
        ("e", Kind::Executable),
        ("l", Kind::Symlink),
    ]);
    for (name, kind) in entries {
        let entry = Entry {
            path: name.into(),
            name: name.into(),
            kind,
            len: 0,
            ok: true,
            modified: None,
        };
        let path = termfiles_files_ui::icon_path(&entry);
        assert!(
            gpui_kit::assets::AllAssets
                .load(path)
                .is_ok_and(|found| found.is_some()),
            "{path} is missing"
        );
    }
    // A drag of more files than one shows this one on its card.
    let path = termfiles_files_ui::FILES_ICON;
    assert!(
        gpui_kit::assets::AllAssets
            .load(path)
            .is_ok_and(|found| found.is_some()),
        "{path} is missing"
    );
}

/// With `[files] empty-cursor`, a pane starts with its cursor on no entry;
/// a click on a row puts it there, and a click below the rows or Escape
/// takes it off again.
#[gpui::test]
fn an_empty_cursor_is_put_on_by_a_click_and_taken_off_beside_the_rows(cx: &mut TestAppContext) {
    let mut settings = termfiles_ui::settings::Settings::default();
    settings.files.empty_cursor = true;
    cx.update(|cx| termfiles_ui::settings::install(cx, settings));
    let (panel, dir, cx) = files_in(cx, "empty-cursor", &["a", "b"]);
    let cursor = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let pane = panel.read(cx).pane.read(cx).state();
            (
                pane.cursor_entry().map(|entry| entry.name.clone()),
                pane.selected_entries().len(),
            )
        })
    };
    assert_eq!(cursor(cx), (None, 0), "on nothing at the start");
    let row: &'static str = format!("file-row {}", dir.join("b").display()).leak();
    let at = cx.debug_bounds(row).expect("b's row").center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cursor(cx), (Some("b".to_string()), 1));
    // Well below the two rows, in the list's empty space.
    let below = gpui::point(at.x, at.y + px(200.0));
    cx.simulate_click(below, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(cursor(cx), (None, 0), "a click on no row");
    cx.simulate_keystrokes("down");
    cx.run_until_parked();
    assert_eq!(cursor(cx), (Some("a".to_string()), 1), "down from nothing");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(cursor(cx), (None, 0), "Escape");
}
