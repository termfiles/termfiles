//! A file pane following its directory as it changes on disk.

use super::*;
use std::fs;
use std::time::{Duration, Instant};

/// The one file pane of the workspace, its directory watched. Parking
/// is allowed for the rest of the test, so the watcher's thread may
/// wake the scheduler.
fn watched_pane(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Entity<FilesPanel> {
    cx.executor().allow_parking();
    let files = file_panels(workspace, cx).remove(0);
    cx.update(|_window, cx| files.update(cx, |files, cx| files.start_watching(cx)));
    files
}

/// Let real time pass, and the test clock with it, until the pane
/// lists `want`; panics after a few seconds.
fn wait_for(files: &Entity<FilesPanel>, want: &[&str], cx: &mut VisualTestContext) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        if listed_names(files, cx) == want {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the pane listed {:?}, never {want:?}",
            listed_names(files, cx)
        );
        std::thread::sleep(Duration::from_millis(20));
        cx.executor().advance_clock(Duration::from_millis(50));
    }
}

/// Directories `a` and `b`, for one test.
fn scratch(name: &str) -> TempDir {
    let dir = TempDir::new(&format!("watch-{name}"));
    fs::create_dir_all(dir.join("a")).unwrap();
    fs::create_dir_all(dir.join("b")).unwrap();
    dir
}

fn layout(dir: &Path) -> String {
    format!(
        r#"
        version = 1
        [root]
        tabs = [{{ files = {{ dir = "{}" }} }}]
        "#,
        dir.display()
    )
}

#[gpui::test]
fn a_file_made_and_removed_on_disk_comes_and_goes(cx: &mut TestAppContext) {
    let dir = scratch("made");
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir.join("a")));
    let files = watched_pane(&workspace, cx);
    wait_for(&files, &[], cx);

    fs::write(dir.join("a/new"), "").unwrap();
    wait_for(&files, &["new"], cx);
    fs::rename(dir.join("a/new"), dir.join("a/renamed")).unwrap();
    wait_for(&files, &["renamed"], cx);
    fs::remove_file(dir.join("a/renamed")).unwrap();
    wait_for(&files, &[], cx);
}

#[gpui::test]
fn a_directory_moved_away_shows_it_is_gone(cx: &mut TestAppContext) {
    let dir = scratch("gone");
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir.join("a")));
    let files = watched_pane(&workspace, cx);
    wait_for(&files, &[], cx);

    fs::rename(dir.join("a"), dir.join("elsewhere")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cx.update(|_window, cx| {
        matches!(
            files.read(cx).pane.read(cx).listing,
            termfiles_files::Listing::Error(_)
        )
    }) {
        assert!(
            Instant::now() < deadline,
            "the pane never showed its directory gone"
        );
        std::thread::sleep(Duration::from_millis(20));
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn the_watch_follows_the_pane_to_another_directory(cx: &mut TestAppContext) {
    let dir = scratch("moved");
    let (workspace, _, cx) = workspace_from(cx, &layout(&dir.join("a")));
    let files = watched_pane(&workspace, cx);
    cx.update(|_window, cx| {
        files.update(cx, |files, cx| files.navigate_to(dir.join("b"), cx));
    });
    wait_for(&files, &[], cx);

    fs::write(dir.join("b/there"), "").unwrap();
    wait_for(&files, &["there"], cx);
}
