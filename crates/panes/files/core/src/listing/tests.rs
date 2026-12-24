//! The listing's state: the cursor and the selection through reloads,
//! clicks and keys, the filter and the order.

use std::sync::Arc;

use termfiles_files_protocol::{Held, Kind, Sort, SortKey, Step};
use termfiles_jobs_core::jobs;

use super::*;

/// A pane on `cwd`, the hidden names shown, nothing read.
fn files(cwd: &str) -> Files {
    let view = ViewOptions {
        show_hidden: true,
        ..ViewOptions::default()
    };
    Files::new(PathBuf::from(cwd), view, false, jobs().0, Arc::new(|_| ()))
}

fn entry(name: &str) -> Entry {
    Entry {
        name: name.to_string(),
        path: PathBuf::from("/tmp").join(name),
        kind: Kind::File,
        len: 0,
        ok: true,
        modified: None,
    }
}

fn pane(names: &[&str]) -> Files {
    let mut pane = files("/tmp");
    pane.set_listing(
        Path::new("/tmp"),
        Ok(names.iter().map(|name| entry(name)).collect()),
    );
    pane
}

fn cursor(pane: &Files) -> Option<&str> {
    pane.state.cursor_entry().map(|e| e.name.as_str())
}

fn selected(pane: &Files) -> Vec<&str> {
    pane.state
        .selected_entries()
        .into_iter()
        .map(|e| e.name.as_str())
        .collect()
}

const CTRL: Held = Held {
    control: true,
    shift: false,
};
const SHIFT: Held = Held {
    control: false,
    shift: true,
};

fn click(pane: &mut Files, ix: usize, modifiers: Held) {
    pane.press(ix, modifiers);
    pane.release(ix, modifiers);
}

#[test]
fn listing_puts_the_cursor_on_the_first_entry_and_selects_it() {
    let pane = pane(&["a", "b"]);
    assert_eq!(cursor(&pane), Some("a"));
    assert_eq!(selected(&pane), ["a"]);
}

#[test]
fn the_cursor_and_the_selection_keep_their_names_across_a_reload() {
    let mut pane = pane(&["a", "b", "c"]);
    pane.move_cursor(Step::entries(2));
    click(&mut pane, 0, CTRL);
    assert_eq!(cursor(&pane), Some("a"));
    assert_eq!(selected(&pane), ["a", "c"]);

    // A different directory order must not move the cursor off the entry
    // the user was looking at.
    pane.set_listing(
        Path::new("/tmp"),
        Ok(vec![entry("c"), entry("b"), entry("a")]),
    );
    assert_eq!(cursor(&pane), Some("a"));
    assert_eq!(selected(&pane), ["c", "a"]);

    // A name that went leaves the selection; the cursor stays on its
    // row, now another name's.
    pane.set_listing(Path::new("/tmp"), Ok(vec![entry("b"), entry("c")]));
    assert_eq!(cursor(&pane), Some("c"));
    assert_eq!(selected(&pane), ["c"]);

    // With nothing selected left, the cursor's row is.
    pane.set_listing(Path::new("/tmp"), Ok(vec![entry("x"), entry("y")]));
    assert_eq!(cursor(&pane), Some("y"));
    assert_eq!(selected(&pane), ["y"]);
}

#[test]
fn the_cursor_wraps_at_both_ends() {
    let mut pane = pane(&["a", "b", "c"]);
    pane.move_cursor(Step::entries(-1));
    assert_eq!(pane.state.cursor, Some(2));
    pane.move_cursor(Step::entries(1));
    assert_eq!(pane.state.cursor, Some(0));
}

#[test]
fn moving_the_cursor_selects_its_row_alone() {
    let mut pane = pane(&["a", "b", "c"]);
    pane.select_all();
    pane.move_cursor(Step::entries(1));
    assert_eq!(selected(&pane), ["b"]);
}

#[test]
fn shift_with_the_arrows_selects_a_range_and_stops_at_the_ends() {
    let mut pane = pane(&["a", "b", "c", "d"]);
    pane.move_cursor(Step::entries(1));
    pane.extend_cursor(Step::entries(1));
    pane.extend_cursor(Step::entries(1));
    assert_eq!(selected(&pane), ["b", "c", "d"]);
    pane.extend_cursor(Step::entries(1));
    assert_eq!(cursor(&pane), Some("d"), "no wrap");
    pane.extend_cursor(Step::entries(-3));
    assert_eq!(selected(&pane), ["a", "b"], "back past the anchor");
}

#[test]
fn a_click_picks_a_row_alone() {
    let mut pane = pane(&["a", "b", "c"]);
    pane.select_all();
    click(&mut pane, 2, Held::default());
    assert_eq!(cursor(&pane), Some("c"));
    assert_eq!(selected(&pane), ["c"]);
}

#[test]
fn ctrl_click_adds_a_row_and_takes_it_out_again() {
    let mut pane = pane(&["a", "b", "c"]);
    click(&mut pane, 2, CTRL);
    assert_eq!(selected(&pane), ["a", "c"]);
    click(&mut pane, 0, CTRL);
    assert_eq!(selected(&pane), ["c"]);
    assert_eq!(cursor(&pane), Some("a"), "the cursor stays where clicked");
}

#[test]
fn shift_click_selects_from_the_last_row_picked() {
    let mut pane = pane(&["a", "b", "c", "d", "e"]);
    click(&mut pane, 1, Held::default());
    click(&mut pane, 3, SHIFT);
    assert_eq!(selected(&pane), ["b", "c", "d"]);
    click(&mut pane, 0, SHIFT);
    assert_eq!(selected(&pane), ["a", "b"], "the anchor stays");
    click(&mut pane, 4, CTRL);
    click(&mut pane, 2, SHIFT);
    assert_eq!(selected(&pane), ["c", "d", "e"], "ctrl-click moves it");
}

#[test]
fn pressing_a_selected_row_keeps_the_selection_for_a_drag() {
    let mut pane = pane(&["a", "b", "c"]);
    pane.select_all();
    pane.press(1, Held::default());
    assert_eq!(selected(&pane), ["a", "b", "c"]);
    let dragged: Vec<String> = pane
        .state
        .dragged_from(1)
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(dragged, ["a", "b", "c"]);
    // No release: it became a drag. A row outside the selection drags
    // alone.
    click(&mut pane, 0, CTRL);
    let dragged: Vec<String> = pane
        .state
        .dragged_from(0)
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(dragged, ["a"]);
}

#[test]
fn the_right_button_moves_the_cursor_keeping_a_selection_it_lands_in() {
    let mut pane = pane(&["a", "b", "c"]);
    click(&mut pane, 1, SHIFT);
    pane.point_at(0);
    assert_eq!(cursor(&pane), Some("a"));
    assert_eq!(selected(&pane), ["a", "b"]);
    pane.point_at(2);
    assert_eq!(selected(&pane), ["c"]);
}

#[test]
fn a_jump_stops_at_the_ends_and_space_toggles_and_steps() {
    let mut pane = pane(&["a", "b", "c", "d"]);
    pane.jump_cursor(Step::entries(10));
    assert_eq!(cursor(&pane), Some("d"), "no wrap");
    pane.cursor_to_end(false);
    assert_eq!(cursor(&pane), Some("a"));
    pane.cursor_to_end(true);
    assert_eq!(cursor(&pane), Some("d"));
    pane.cursor_to_end(false);

    // "a" is selected as the cursor's row: Space takes it out.
    pane.toggle_and_step();
    assert_eq!(selected(&pane), Vec::<&str>::new());
    assert_eq!(cursor(&pane), Some("b"));
    pane.toggle_and_step();
    pane.toggle_and_step();
    assert_eq!(selected(&pane), ["b", "c"]);
    assert_eq!(cursor(&pane), Some("d"));
    pane.toggle_and_step();
    pane.toggle_and_step();
    assert_eq!(
        selected(&pane),
        ["b", "c"],
        "d in, then out again, on the last"
    );
    assert_eq!(cursor(&pane), Some("d"));
}

#[test]
fn going_up_lands_on_the_directory_come_out_of() {
    let mut pane = files("/a/b/c");
    pane.set_cwd(PathBuf::from("/a"));
    pane.set_listing(
        Path::new("/a"),
        Ok(vec![entry("alpha"), entry("b"), entry("zeta")]),
    );
    assert_eq!(cursor(&pane), Some("b"));
    assert_eq!(selected(&pane), ["b"]);

    // Back down the way it came, the next step along it.
    pane.set_cwd(PathBuf::from("/a/b"));
    pane.set_listing(Path::new("/a/b"), Ok(vec![entry("a"), entry("c")]));
    assert_eq!(cursor(&pane), Some("c"));
    // Up twice and down again: still known.
    pane.set_cwd(PathBuf::from("/"));
    pane.set_listing(Path::new("/"), Ok(vec![entry("a"), entry("z")]));
    assert_eq!(cursor(&pane), Some("a"));
    pane.set_cwd(PathBuf::from("/a"));
    pane.set_listing(Path::new("/a"), Ok(vec![entry("alpha"), entry("b")]));
    assert_eq!(cursor(&pane), Some("b"));

    // Off the trail (to a sibling), or past its end, starts at the top,
    // and the trail is where the pane is now.
    pane.set_cwd(PathBuf::from("/a/zeta"));
    pane.set_listing(Path::new("/a/zeta"), Ok(vec![entry("one"), entry("two")]));
    assert_eq!(cursor(&pane), Some("one"));
    pane.set_cwd(PathBuf::from("/elsewhere"));
    pane.set_listing(Path::new("/elsewhere"), Ok(vec![entry("x"), entry("zeta")]));
    assert_eq!(cursor(&pane), Some("x"));
}

#[test]
fn the_cursor_goes_to_a_name_wanted_once_a_listing_has_it() {
    let mut pane = pane(&["a", "b"]);
    pane.put_cursor_on("b");
    assert_eq!(cursor(&pane), Some("b"));
    pane.put_cursor_on("new");
    assert_eq!(cursor(&pane), Some("b"), "not there yet");
    pane.set_listing(
        Path::new("/tmp"),
        Ok(vec![entry("a"), entry("b"), entry("new")]),
    );
    assert_eq!(cursor(&pane), Some("new"));
    assert_eq!(selected(&pane), ["new"]);
    let targets: Vec<&str> = pane
        .state
        .targets()
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(targets, ["new"]);
}

/// A listing scrolls to its cursor when its directory is moved to, or has a
/// name wanted, and not when it is only read again.
#[test]
fn a_listing_scrolls_to_the_cursor_only_where_it_puts_it() {
    let mut pane = pane(&["a", "b"]);
    assert!(pane.update().scroll_to_cursor, "first shown");
    let read = |pane: &mut Files, dir: &str, names: &[&str]| {
        let entries = names.iter().map(|name| entry(name)).collect();
        pane.set_listing(Path::new(dir), Ok(entries));
        pane.update().scroll_to_cursor
    };
    assert!(!read(&mut pane, "/tmp", &["a", "b", "c"]), "read again");
    pane.put_cursor_on("new");
    assert!(!pane.update().scroll_to_cursor, "not there yet");
    assert!(read(&mut pane, "/tmp", &["a", "new"]));
    pane.set_cwd(PathBuf::from("/"));
    assert!(read(&mut pane, "/", &["etc", "tmp"]), "moved to");
    assert_eq!(cursor(&pane), Some("tmp"));
}

#[test]
fn an_empty_listing_has_no_cursor() {
    let mut pane = files("/tmp");
    pane.move_cursor(Step::entries(1));
    pane.extend_cursor(Step::entries(1));
    assert_eq!(pane.state.cursor, None);
    assert!(pane.state.cursor_entry().is_none());
    assert!(pane.state.selected_entries().is_empty());
}

#[test]
fn an_error_replaces_the_listing() {
    let mut pane = pane(&["a"]);
    pane.set_listing(Path::new("/tmp"), Err("permission denied".into()));
    assert!(pane.state.entries().is_empty());
    assert_eq!(pane.state.cursor, None);
    assert!(pane.state.selected_entries().is_empty());
    assert!(
        matches!(pane.state.listing, Listing::Error(message) if message == "permission denied")
    );
}

#[test]
fn an_empty_directory_is_empty_not_an_error() {
    let mut pane = pane(&["a"]);
    pane.set_listing(Path::new("/tmp"), Ok(Vec::new()));
    assert!(pane.state.entries().is_empty());
    assert!(matches!(pane.state.listing, Listing::Entries(entries) if entries.is_empty()));
    assert_eq!(pane.state.cursor, None);
}

/// A slow read of a directory the pane has already left must not land on
/// top of the directory it moved to.
#[test]
fn a_listing_for_a_directory_already_left_is_dropped() {
    let mut pane = pane(&["a"]);
    pane.set_cwd(PathBuf::from("/new"));

    assert!(!pane.set_listing(Path::new("/tmp"), Ok(vec![entry("stale")])));
    assert!(pane.state.entries().is_empty());

    assert!(pane.set_listing(Path::new("/new"), Ok(vec![entry("fresh")])));
    assert_eq!(cursor(&pane), Some("fresh"));
}

fn shown(pane: &Files) -> Vec<&str> {
    pane.state
        .rows()
        .iter()
        .map(|row| pane.state.entries()[row.entry].name.as_str())
        .collect()
}

#[test]
fn a_filter_shows_the_matching_names_best_first_with_the_cursor_on_the_best() {
    let mut pane = pane(&["Cargo.lock", "Cargo.toml", "crates", "README.md"]);
    pane.move_cursor(Step::entries(3));
    pane.set_filter("cr");
    assert_eq!(shown(&pane), ["crates", "Cargo.lock", "Cargo.toml"]);
    assert_eq!(cursor(&pane), Some("crates"));
    assert_eq!(selected(&pane), ["crates"]);
    assert_eq!(pane.state.rows()[0].marks, [0, 1]);

    pane.set_filter("zzz");
    assert!(shown(&pane).is_empty());
    assert_eq!(pane.state.cursor, None);
    assert!(pane.state.selected_entries().is_empty());
}

#[test]
fn clearing_the_filter_shows_every_row_and_keeps_the_cursor() {
    let mut pane = pane(&["a", "b", "c"]);
    pane.set_filter("c");
    pane.set_filter("");
    assert_eq!(shown(&pane), ["a", "b", "c"]);
    assert_eq!(cursor(&pane), Some("c"));
}

#[test]
fn keys_and_ranges_go_by_the_rows_shown() {
    let mut pane = pane(&["ab", "b", "xab", "yab"]);
    pane.set_filter("ab");
    assert_eq!(shown(&pane), ["ab", "xab", "yab"]);
    pane.move_cursor(Step::entries(1));
    assert_eq!(cursor(&pane), Some("xab"));
    pane.extend_cursor(Step::entries(1));
    assert_eq!(selected(&pane), ["xab", "yab"]);
    pane.select_all();
    assert_eq!(selected(&pane), ["ab", "xab", "yab"], "not the hidden b");
    pane.move_cursor(Step::entries(1));
    assert_eq!(cursor(&pane), Some("ab"), "wraps among the rows shown");
}

#[test]
fn a_reread_keeps_the_filter() {
    let mut pane = pane(&["note", "other"]);
    pane.set_filter("no");
    pane.set_listing(
        Path::new("/tmp"),
        Ok(vec![entry("new-note"), entry("note"), entry("other")]),
    );
    assert_eq!(shown(&pane), ["note", "new-note"]);
    assert_eq!(cursor(&pane), Some("note"));

    pane.set_cwd(PathBuf::from("/elsewhere"));
    assert_eq!(pane.state.filter(), "", "a move clears it");
}

#[test]
fn hidden_names_come_and_go_and_the_cursor_keeps_its_name() {
    let mut pane = pane(&[".config", "a", "b"]);
    pane.move_cursor(Step::entries(2));
    assert_eq!(cursor(&pane), Some("b"));
    pane.set_view_options(ViewOptions::default());
    assert_eq!(shown(&pane), ["a", "b"]);
    assert_eq!(cursor(&pane), Some("b"));
    pane.set_filter("c");
    assert!(
        shown(&pane).is_empty(),
        "the filter does not find it either"
    );
    pane.set_filter("");
    pane.set_view_options(ViewOptions {
        show_hidden: true,
        ..ViewOptions::default()
    });
    assert_eq!(shown(&pane), [".config", "a", "b"]);
}

/// A new order puts the rows in it, the cursor staying on its name.
#[test]
fn a_sort_reorders_the_rows_and_the_cursor_keeps_its_name() {
    let mut pane = pane(&["a", "b", "c"]);
    pane.move_cursor(Step::entries(1));
    let reversed = ViewOptions {
        sort: Sort {
            key: SortKey::Name,
            reverse: true,
        },
        ..pane.state.view_options()
    };
    pane.set_view_options(reversed);
    assert_eq!(shown(&pane), ["c", "b", "a"]);
    assert_eq!(cursor(&pane), Some("b"));
    assert_eq!(pane.state.view_options(), reversed);
}

/// Only a move the user makes is told, once, and only to another entry:
/// not where a listing, a reload or the program puts the cursor.
#[test]
fn only_a_move_by_hand_to_another_entry_is_told() {
    let mut pane = pane(&["a", "b", "c"]);
    assert_eq!(pane.take_hand_move(), None, "the first listing's cursor");

    pane.move_cursor(Step::entries(1));
    assert_eq!(pane.take_hand_move(), Some(PathBuf::from("/tmp/b")));
    assert_eq!(pane.take_hand_move(), None, "told once");

    pane.extend_cursor(Step::entries(-5));
    assert_eq!(pane.take_hand_move(), Some(PathBuf::from("/tmp/a")));
    pane.extend_cursor(Step::entries(-1));
    assert_eq!(pane.take_hand_move(), None, "it stayed on a");

    pane.set_filter("c");
    assert_eq!(
        pane.take_hand_move(),
        Some(PathBuf::from("/tmp/c")),
        "the search"
    );
    pane.set_filter("");

    pane.take_hand_move();
    pane.put_cursor_on("b");
    pane.set_listing(Path::new("/tmp"), Ok(vec![entry("c"), entry("b")]));
    assert_eq!(
        pane.take_hand_move(),
        None,
        "put there, or kept by a reload"
    );
}

/// A pane whose cursor may be on no entry, listing `names`.
fn pane_with_empty_cursor(names: &[&str]) -> Files {
    let mut pane = files("/tmp");
    pane.empty_cursor = true;
    pane.set_listing(
        Path::new("/tmp"),
        Ok(names.iter().map(|name| entry(name)).collect()),
    );
    pane
}

#[test]
fn an_empty_cursor_starts_on_nothing_and_a_key_puts_it_on_an_end() {
    let mut pane = pane_with_empty_cursor(&["a", "b", "c"]);
    assert_eq!(cursor(&pane), None);
    assert!(selected(&pane).is_empty());
    pane.move_cursor(Step::entries(1));
    assert_eq!(
        cursor(&pane),
        Some("a"),
        "down from nothing is the first row"
    );
    pane.clear_cursor();
    pane.move_cursor(Step::entries(-1));
    assert_eq!(cursor(&pane), Some("c"), "up from nothing is the last row");
    pane.clear_cursor();
    pane.jump_cursor(Step::entries(2));
    assert_eq!(
        cursor(&pane),
        Some("b"),
        "a page down counts from before the first"
    );
}

#[test]
fn an_empty_cursor_is_taken_off_by_escape_or_a_press_beside_the_rows() {
    let mut pane = pane_with_empty_cursor(&["a", "b", "c"]);
    click(&mut pane, 1, Held::default());
    pane.press_beside_rows();
    assert_eq!(
        cursor(&pane),
        Some("b"),
        "a press a row took is not beside them"
    );
    pane.press_beside_rows();
    assert_eq!((cursor(&pane), selected(&pane)), (None, vec![]));
    pane.move_cursor(Step::entries(1));
    pane.select_all();
    pane.clear_cursor();
    assert_eq!((cursor(&pane), selected(&pane)), (None, vec![]));
}

#[test]
fn a_cursor_that_must_be_on_a_row_stays_on_one() {
    let mut pane = pane(&["a", "b", "c"]);
    pane.press_beside_rows();
    assert_eq!(cursor(&pane), Some("a"));
    pane.select_all();
    pane.clear_cursor();
    assert_eq!((cursor(&pane), selected(&pane)), (Some("a"), vec!["a"]));
}

#[test]
fn an_empty_cursor_stays_empty_through_a_reload_and_the_filter() {
    let mut pane = pane_with_empty_cursor(&["a", "b", "c"]);
    pane.set_listing(Path::new("/tmp"), Ok(vec![entry("a"), entry("b")]));
    assert_eq!(cursor(&pane), None);
    pane.set_filter("b");
    assert_eq!(
        cursor(&pane),
        Some("b"),
        "the search puts it on the best match"
    );
    pane.clear_cursor();
    pane.set_filter("");
    assert_eq!(cursor(&pane), None);
}

#[test]
fn an_empty_cursor_still_lands_on_the_folder_come_up_from() {
    let mut pane = files("/tmp/a/b");
    pane.empty_cursor = true;
    pane.set_cwd(PathBuf::from("/tmp/a"));
    pane.set_listing(Path::new("/tmp/a"), Ok(vec![entry("b"), entry("c")]));
    assert_eq!(cursor(&pane), Some("b"));
    pane.set_cwd(PathBuf::from("/tmp/elsewhere"));
    pane.set_listing(Path::new("/tmp/elsewhere"), Ok(vec![entry("x")]));
    assert_eq!(
        cursor(&pane),
        None,
        "a folder not come up to starts on nothing"
    );
}

/// `lines` lines down in a grid three across.
fn down(lines: isize) -> Step {
    Step { lines, across: 3 }
}

/// A grid three across, its last line short: `a b c`, `d e f`, `g`.
const GRID: [&str; 7] = ["a", "b", "c", "d", "e", "f", "g"];

#[test]
fn a_line_up_or_down_a_grid_keeps_the_column_and_wraps() {
    let mut pane = pane(&GRID);
    pane.move_cursor(Step::entries(1));
    pane.move_cursor(down(1));
    assert_eq!(cursor(&pane), Some("e"), "under b");
    assert_eq!(selected(&pane), ["e"]);
    pane.move_cursor(down(1));
    assert_eq!(cursor(&pane), Some("g"), "nothing under e: the last");
    pane.move_cursor(down(1));
    assert_eq!(cursor(&pane), Some("a"), "round to the top of g's column");
    pane.move_cursor(down(-1));
    assert_eq!(cursor(&pane), Some("g"), "and back");

    pane.move_cursor(down(-1));
    pane.move_cursor(Step::entries(-1));
    assert_eq!(
        cursor(&pane),
        Some("c"),
        "left of a line is the line before"
    );
}

#[test]
fn shift_and_a_page_stop_at_a_grids_first_and_last_lines() {
    let mut pane = pane(&GRID);
    pane.move_cursor(Step::entries(1));
    pane.extend_cursor(down(1));
    assert_eq!(selected(&pane), ["b", "c", "d", "e"], "in the order shown");
    pane.extend_cursor(down(1));
    pane.extend_cursor(down(1));
    assert_eq!(cursor(&pane), Some("g"), "no wrap");
    pane.extend_cursor(down(-5));
    assert_eq!(cursor(&pane), Some("a"), "g's column, at the top");
    assert_eq!(selected(&pane), ["a", "b"]);

    pane.jump_cursor(Step::entries(2));
    pane.jump_cursor(down(10));
    assert_eq!(cursor(&pane), Some("g"));
    pane.jump_cursor(Step::entries(-1));
    pane.jump_cursor(down(-10));
    assert_eq!(cursor(&pane), Some("c"), "up in f's column");
}

#[test]
fn an_empty_cursor_enters_a_grid_at_an_end() {
    let mut pane = pane_with_empty_cursor(&GRID);
    pane.move_cursor(down(1));
    assert_eq!(cursor(&pane), Some("a"));
    pane.clear_cursor();
    pane.move_cursor(down(-1));
    assert_eq!(cursor(&pane), Some("g"));
}
