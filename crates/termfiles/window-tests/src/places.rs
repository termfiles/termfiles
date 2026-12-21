//! The places pane: a click on one of its folders feeds it to the panes it
//! feeds its directory, and says how to name them where it feeds none.

use std::fs;

use super::file_drops::notice;
use super::preview::{shown, the_preview};
use super::*;
use termfiles_ui::actions::workspace::FeedDirectory;
use termfiles_ui::places::Place;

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
    cx.update(|_, cx| termfiles_ui::places::install(cx, places));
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
