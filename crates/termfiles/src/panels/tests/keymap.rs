//! The keymap's contexts, through real keystrokes: a binding fires in
//! the pane whose context it names, and nowhere else.

use super::*;
use termfiles_files::{Entry, Kind};

fn entry(name: &str) -> Entry {
    Entry {
        name: name.to_string(),
        path: PathBuf::from("/").join(name),
        kind: Kind::File,
        len: 0,
        ok: true,
        modified: None,
    }
}

/// A file pane, focused, listing `names` under `/`.
fn files_showing<'a>(
    cx: &'a mut TestAppContext,
    names: &[&str],
) -> (Entity<FilesPanel>, &'a mut VisualTestContext) {
    init_kit(cx);
    let entries: Vec<Entry> = names.iter().map(|name| entry(name)).collect();
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let panel = FilesPanel::new(PathBuf::from("/"), cx);
        panel.pane.update(cx, |files, _| {
            files.set_listing(&PathBuf::from("/"), Ok(entries))
        });
        panel.focus.focus(window, cx);
        panel
    });
    cx.run_until_parked();
    (panel, cx)
}

fn selected_name(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_window, cx| {
        panel
            .read(cx)
            .pane
            .read(cx)
            .cursor_entry()
            .map(|entry| entry.name.clone())
    })
}

/// The file pane's keys are bindings now, in its own context.
#[gpui::test]
fn the_arrow_keys_move_the_file_selection(cx: &mut TestAppContext) {
    let (panel, cx) = files_showing(cx, &["a", "b", "c"]);
    assert_eq!(selected_name(&panel, cx).as_deref(), Some("a"));

    cx.simulate_keystrokes("down down");
    assert_eq!(selected_name(&panel, cx).as_deref(), Some("c"));
    cx.simulate_keystrokes("up");
    assert_eq!(selected_name(&panel, cx).as_deref(), Some("b"));
}

/// The names the pane shows, in the order shown, and whether its search
/// bar is open.
fn shown(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> (Vec<String>, bool) {
    cx.update(|_window, cx| {
        let panel = panel.read(cx);
        let pane = panel.pane.read(cx);
        let names = pane
            .rows()
            .iter()
            .map(|row| pane.entries()[row.entry].name.clone())
            .collect();
        (names, panel.searching())
    })
}

/// A file pane on a fresh directory holding `names` (a name ending in
/// `/` a directory), focused.
fn files_in<'a>(
    cx: &'a mut TestAppContext,
    test: &str,
    names: &[&str],
) -> (Entity<FilesPanel>, TempDir, &'a mut VisualTestContext) {
    init_kit(cx);
    let dir = TempDir::new(&format!("search-{test}"));
    for name in names {
        match name.strip_suffix('/') {
            Some(sub) => std::fs::create_dir_all(dir.join(sub)).unwrap(),
            None => std::fs::write(dir.join(name), "").unwrap(),
        }
    }
    let start = dir.to_path_buf();
    let (panel, cx) = cx.add_window_view(move |window, cx| {
        let mut panel = FilesPanel::new(start, cx);
        panel.reload(cx);
        panel.focus.focus(window, cx);
        panel
    });
    cx.run_until_parked();
    (panel, dir, cx)
}

fn listing_has_keys(panel: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, cx| panel.read(cx).focus.is_focused(window))
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| name.to_string()).collect()
}

/// A character typed on the listing opens the search bar with it; the
/// field then takes the rest and edits it, the arrows still move the
/// cursor, emptying it leaves it open (Backspace on nothing going
/// nowhere), and Escape closes it, giving the listing the keyboard back.
#[gpui::test]
fn typing_on_the_listing_opens_the_search_bar(cx: &mut TestAppContext) {
    let (panel, dir, cx) = files_in(cx, "typed", &["alpha", "beta", "bravo", "lab"]);

    cx.simulate_keystrokes("b");
    assert_eq!(shown(&panel, cx), (names(&["beta", "bravo", "lab"]), true));
    cx.simulate_keystrokes("r");
    assert_eq!(shown(&panel, cx), (names(&["bravo"]), true));
    cx.simulate_keystrokes("backspace down");
    assert_eq!(selected_name(&panel, cx).as_deref(), Some("bravo"));

    cx.simulate_keystrokes("backspace backspace");
    let all = names(&["alpha", "beta", "bravo", "lab"]);
    assert_eq!(
        shown(&panel, cx),
        (all.clone(), true),
        "emptied, still open"
    );
    assert_eq!(
        cwd_of(&panel, cx),
        *dir,
        "Backspace on nothing went nowhere"
    );

    cx.simulate_keystrokes("escape");
    assert_eq!(shown(&panel, cx), (all, false));
    assert!(listing_has_keys(&panel, cx));
    cx.simulate_keystrokes("down");
    assert_eq!(selected_name(&panel, cx).as_deref(), Some("lab"));
}

/// Enter in the field opens the row under the cursor; going into a
/// directory closes the bar, and the listing has the keyboard.
#[gpui::test]
fn enter_in_the_search_bar_goes_into_the_directory(cx: &mut TestAppContext) {
    let (panel, dir, cx) = files_in(cx, "enter", &["inner/", "notes"]);
    std::fs::write(dir.join("inner/file"), "").unwrap();

    cx.simulate_keystrokes("i n enter");
    cx.run_until_parked();
    assert_eq!(cwd_of(&panel, cx), dir.join("inner"));
    assert_eq!(shown(&panel, cx), (names(&["file"]), false));
    assert!(listing_has_keys(&panel, cx));
}

/// With `[files] vim-keys`, the listing moves by vim's keys and a
/// character no longer opens the search bar; `/` does, and in it the same
/// characters are text.
#[gpui::test]
fn vim_keys_move_about_the_listing_and_slash_searches(cx: &mut TestAppContext) {
    let mut settings = crate::settings::Settings::default();
    settings.files.vim_keys = true;
    cx.update(|cx| cx.set_global(settings));
    let (panel, dir, cx) = files_in(cx, "vim", &["inner/", "alpha", "beta", "gamma"]);
    let cursor = |cx: &mut VisualTestContext| selected_name(&panel, cx);

    cx.simulate_keystrokes("j j");
    assert_eq!(cursor(cx).as_deref(), Some("beta"));
    assert!(
        !shown(&panel, cx).1,
        "a character is a command, not a search"
    );
    cx.simulate_keystrokes("k");
    assert_eq!(cursor(cx).as_deref(), Some("alpha"));
    cx.simulate_keystrokes("shift-g");
    assert_eq!(cursor(cx).as_deref(), Some("gamma"));
    cx.simulate_keystrokes("g g");
    assert_eq!(cursor(cx).as_deref(), Some("inner"));

    // Space takes the cursor's row out of the selection, or puts it in,
    // and steps down.
    cx.simulate_keystrokes("space space");
    let selected = cx.update(|_, cx| {
        let pane = panel.read(cx).pane.read(cx);
        pane.selected_entries()
            .iter()
            .map(|entry| entry.name.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(selected, ["alpha"]);
    assert_eq!(cursor(cx).as_deref(), Some("beta"));

    cx.simulate_keystrokes("/ a l");
    assert!(shown(&panel, cx).1);
    let typed = cx.update(|_, cx| panel.read(cx).pane.read(cx).filter().to_string());
    assert_eq!(typed, "al", "in the field, characters are text");
    // Enter leaves the field for the listing, the rows still narrowed,
    // and the listing's keys work on them.
    cx.simulate_keystrokes("backspace enter");
    assert_eq!(
        shown(&panel, cx),
        (names(&["alpha", "beta", "gamma"]), true)
    );
    assert!(listing_has_keys(&panel, cx));
    assert_eq!(cwd_of(&panel, cx), *dir, "nothing was opened");
    cx.simulate_keystrokes("j");
    assert_eq!(cursor(cx).as_deref(), Some("beta"));
    // On the listing, Escape closes the bar.
    cx.simulate_keystrokes("escape");
    assert!(!shown(&panel, cx).1);
    cx.simulate_keystrokes("f f");
    assert!(shown(&panel, cx).1, "f opens it too");
    let typed = cx.update(|_, cx| panel.read(cx).pane.read(cx).filter().to_string());
    assert_eq!(typed, "f", "and the next f is text");
    cx.simulate_keystrokes("escape");
    assert!(!shown(&panel, cx).1);

    // On a file, `l` does nothing: opening is `o` and Enter. Were it
    // opened, the opener would leave a mark.
    let mark = dir.join("opened");
    let script = dir.join("opener.sh");
    std::fs::write(&script, format!("touch '{}'\n", mark.display())).unwrap();
    cx.update(|_, cx| {
        let mut settings = crate::settings::Settings::get(cx).clone();
        settings.files.opener = format!("sh {}", script.display());
        cx.set_global(settings);
    });
    cx.simulate_keystrokes("g g j l");
    cx.run_until_parked();
    assert_eq!(cursor(cx).as_deref(), Some("alpha"));
    assert_eq!(cwd_of(&panel, cx), *dir);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!mark.exists(), "l opened a file");

    cx.simulate_keystrokes("g g l");
    cx.run_until_parked();
    assert_eq!(cwd_of(&panel, cx), dir.join("inner"));
    cx.simulate_keystrokes("h");
    cx.run_until_parked();
    assert_eq!(cwd_of(&panel, cx), *dir);
}

/// Back up in the parent, the cursor is on the directory just left.
#[gpui::test]
fn going_up_puts_the_cursor_on_the_directory_left(cx: &mut TestAppContext) {
    let (panel, dir, cx) = files_in(cx, "up", &["apple/", "inner/", "zebra/", "notes"]);
    std::fs::create_dir_all(dir.join("inner/before")).unwrap();
    std::fs::create_dir_all(dir.join("inner/deep")).unwrap();
    let step = |keys: &str, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
    };
    // Down two: inner, then deep (the second row there).
    step("down enter", cx);
    step("down enter", cx);
    assert_eq!(cwd_of(&panel, cx), dir.join("inner/deep"));
    step("backspace", cx);
    assert_eq!(selected_name(&panel, cx).as_deref(), Some("deep"));
    step("backspace", cx);
    assert_eq!(cwd_of(&panel, cx), *dir);
    assert_eq!(selected_name(&panel, cx).as_deref(), Some("inner"));
    // Back down the way it came.
    step("enter", cx);
    assert_eq!(selected_name(&panel, cx).as_deref(), Some("deep"));
}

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

    cx.dispatch_action(crate::actions::files::ToggleSizeColumn);
    cx.run_until_parked();
    assert!(cell("size", cx).is_none(), "the size left out");
    assert!(cell("time", cx).is_some(), "the time kept");
    cx.dispatch_action(crate::actions::files::ToggleModifiedColumn);
    cx.run_until_parked();
    assert!(cell("time", cx).is_none(), "the time left out too");
    let columns = cx.update(|_window, cx| panel.read(cx).view_options(cx).columns);
    assert_eq!(
        columns,
        termfiles_files::Columns {
            size: false,
            modified: false
        }
    );

    cx.dispatch_action(crate::actions::files::ToggleSizeColumn);
    cx.run_until_parked();
    assert!(cell("size", cx).is_some(), "the size back");
}

/// The right-click menu's Sort By sorts this pane: driven by the keyboard,
/// as the menu has no selectors to click. Down from nothing picked reaches
/// Sort By as the ninth item (Open With…, the seven on files, then it),
/// Right opens it on Name, and Down Enter picks Size; doing it again turns
/// the order round.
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
        cx.simulate_keystrokes("down down down down down down down down down right down enter");
        cx.run_until_parked();
    };
    assert_eq!(sort(cx).key, termfiles_files::SortKey::Name);
    pick_size(cx);
    assert_eq!(
        sort(cx),
        termfiles_files::Sort {
            key: termfiles_files::SortKey::Size,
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
    let mut settings = crate::settings::Settings::default();
    settings.files.vim_keys = true;
    cx.update(|cx| cx.set_global(settings));
    let (_panel, _dir, cx) = files_in(cx, "menu-keys", &["a"]);
    let at = gpui::point(px(100.0), px(60.0));
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("down down down down down down down down down right");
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
    assert_eq!(sort(cx).key, termfiles_files::SortKey::Size);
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
    assert_eq!(sort(cx).key, termfiles_files::SortKey::Modified);
    click("name", cx);
    assert_eq!(sort(cx), termfiles_files::Sort::default());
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

    cx.dispatch_action(crate::actions::files::ToggleSizeColumn);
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
        position: gpui::point(px(100.0), px(60.0)),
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

/// A new pane leaves hidden names out, as the settings have it by
/// default; Ctrl+H brings them in and takes them out again.
#[gpui::test]
fn ctrl_h_shows_and_hides_hidden_names(cx: &mut TestAppContext) {
    let (panel, _dir, cx) = files_in(cx, "hidden", &[".config", "notes"]);
    assert_eq!(shown(&panel, cx).0, names(&["notes"]));
    cx.simulate_keystrokes("ctrl-h");
    assert_eq!(shown(&panel, cx).0, names(&[".config", "notes"]));
    cx.simulate_keystrokes("ctrl-h");
    assert_eq!(shown(&panel, cx).0, names(&["notes"]));
}

/// With vim's keys, `,n` sorts by name and again turns it round, and `.`
/// shows the hidden names.
#[gpui::test]
fn vim_keys_sort_and_show_hidden_names(cx: &mut TestAppContext) {
    let mut settings = crate::settings::Settings::default();
    settings.files.vim_keys = true;
    cx.update(|cx| cx.set_global(settings));
    let (panel, _dir, cx) = files_in(cx, "vim-view", &["inner/", ".hidden", "alpha", "beta"]);
    assert_eq!(shown(&panel, cx).0, names(&["inner", "alpha", "beta"]));

    cx.simulate_keystrokes(", n");
    assert_eq!(
        shown(&panel, cx).0,
        names(&["inner", "beta", "alpha"]),
        "the other way round"
    );
    cx.simulate_keystrokes(", n");
    assert_eq!(shown(&panel, cx).0, names(&["inner", "alpha", "beta"]));
    cx.simulate_keystrokes(".");
    assert_eq!(
        shown(&panel, cx).0,
        names(&["inner", ".hidden", "alpha", "beta"])
    );
    let sort = cx.update(|_, cx| panel.read(cx).view_options(cx).sort);
    assert_eq!(sort, termfiles_files::Sort::default());
}

/// Ctrl+F opens the bar empty; Escape on the listing closes an open one
/// before it does anything to the selection.
#[gpui::test]
fn ctrl_f_opens_the_search_bar_and_escape_closes_it(cx: &mut TestAppContext) {
    let (panel, _dir, cx) = files_in(cx, "ctrlf", &["one", "two"]);
    cx.simulate_keystrokes("ctrl-f");
    assert_eq!(shown(&panel, cx), (names(&["one", "two"]), true));
    cx.simulate_keystrokes("t w");
    assert_eq!(shown(&panel, cx), (names(&["two"]), true));

    cx.update(|window, cx| panel.update(cx, |panel, cx| panel.focus.focus(window, cx)));
    cx.simulate_keystrokes("escape");
    assert_eq!(shown(&panel, cx), (names(&["one", "two"]), false));
}

/// Ctrl+Shift+C is bound in the terminal's context, and copies there.
#[gpui::test]
fn the_copy_chord_copies_in_a_terminal(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"hello world");
    let from = cell_point(&panel, 6.1, cx);
    let to = cell_point(&panel, 10.9, cx);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.simulate_keystrokes("ctrl-shift-c");
    assert_eq!(
        cx.update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("world".to_string()),
    );
}

/// A key the file pane binds still reaches the program in a terminal:
/// the binding lives in the `Files` context, which a terminal is not in.
/// Home in a terminal is the program's own key, `ESC [ H`.
#[gpui::test]
fn a_file_pane_binding_does_not_take_a_terminal_key(cx: &mut TestAppContext) {
    let (panel, cx) = terminal_showing(cx, b"");
    let at = cell_point(&panel, 0.5, cx);
    // Focus the terminal, as a click on it does.
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    wait_for_screen(&panel, "^[[H", cx)
        .unwrap_or_else(|screen| panic!("Home never reached the program:\n{screen}"));
}
