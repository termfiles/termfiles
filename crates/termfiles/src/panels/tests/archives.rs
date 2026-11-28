//! A file pane going into an archive and out of it, through a mounter that
//! makes a directory in place of a FUSE mount (which a test cannot make).

use std::sync::{Arc, Mutex};

use super::*;
use crate::archives::{Archives, MountError, Mounter};

/// Mounts by filling the mount's directory with what every archive here
/// holds: `inside.txt` and `sub/deep.txt`. Notes each unmount.
#[derive(Default)]
struct FakeMounts {
    unmounted: Mutex<Vec<PathBuf>>,
}

impl Mounter for FakeMounts {
    fn mount(&self, _archive: &Path, at: &Path, _read_only: bool) -> Result<(), MountError> {
        std::fs::create_dir_all(at.join("sub")).unwrap();
        std::fs::write(at.join("inside.txt"), "").unwrap();
        std::fs::write(at.join("sub/deep.txt"), "").unwrap();
        Ok(())
    }

    fn unmount(&self, at: &Path, _lazy: bool) -> Result<(), String> {
        // What was mounted goes, leaving the empty directory a mount was on.
        std::fs::remove_dir_all(at).unwrap();
        std::fs::create_dir(at).unwrap();
        self.unmounted.lock().unwrap().push(at.to_path_buf());
        Ok(())
    }
}

/// A directory holding `a.zip` and `notes`, the archives mounted in it, and
/// a workspace of one file pane on it.
struct Setup {
    dir: TempDir,
    mounts: Arc<FakeMounts>,
    workspace: Entity<Workspace>,
}

fn set_up<'a>(
    cx: &'a mut TestAppContext,
    test: &str,
    start: Option<&str>,
) -> (Setup, &'a mut VisualTestContext) {
    set_up_with(cx, test, start, "")
}

/// [`set_up`], with `more` (a layout's tabs, after a comma) beside the file
/// pane.
fn set_up_with<'a>(
    cx: &'a mut TestAppContext,
    test: &str,
    start: Option<&str>,
    more: &str,
) -> (Setup, &'a mut VisualTestContext) {
    let dir = TempDir::new(&format!("archives-{test}"));
    std::fs::write(dir.join("a.zip"), "").unwrap();
    std::fs::write(dir.join("notes"), "").unwrap();
    let mounts = Arc::new(FakeMounts::default());
    let root = dir.join("mounts");
    cx.update(|cx| cx.set_global(Archives::new(root, mounts.clone())));
    let start = start.map_or_else(|| dir.to_path_buf(), |inside| dir.join(inside));
    let layout = format!(
        "version = 1\n[root]\ntabs = [{{ files = {{ dir = \"{}\" }} }}{more}]",
        start.display()
    );
    let (workspace, _, cx) = workspace_from(cx, &layout);
    cx.run_until_parked();
    (
        Setup {
            dir,
            mounts,
            workspace,
        },
        cx,
    )
}

fn the_pane(setup: &Setup, cx: &mut VisualTestContext) -> Entity<FilesPanel> {
    file_panels(&setup.workspace, cx).remove(0)
}

fn mount_of_a(setup: &Setup, cx: &mut VisualTestContext) -> Option<PathBuf> {
    let archive = setup.dir.join("a.zip");
    cx.update(|_, cx| {
        Archives::get(cx)?
            .mount_of(&archive)
            .map(|mount| mount.at.clone())
    })
}

/// Open the file at `path` in the pane, as Enter does.
fn open(files: &Entity<FilesPanel>, path: PathBuf, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        files.update(cx, |files, cx| {
            files.open_path(path, termfiles_files::Kind::File, window, cx)
        })
    });
    cx.run_until_parked();
}

/// Enter on an archive goes into it: the pane lists its mount, the header
/// shows the path through the archive, and up from its top is out of it,
/// onto it, with the archive unmounted.
#[gpui::test]
fn enter_goes_into_an_archive_and_up_comes_out_onto_it(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "in-out", None);
    let files = the_pane(&setup, cx);
    open(&files, setup.dir.join("a.zip"), cx);

    let at = mount_of_a(&setup, cx).expect("mounted");
    assert_eq!(cwd_of(&files, cx), at);
    assert_eq!(listed_names(&files, cx), ["sub", "inside.txt"]);
    let header = cx.update(|_, cx| files.read(cx).pane.read(cx).display_path());
    assert_eq!(header, setup.dir.join("a.zip").display().to_string());

    cx.update(|window, cx| window.dispatch_action(Box::new(crate::actions::files::GoToParent), cx));
    cx.run_until_parked();
    assert_eq!(
        cwd_of(&files, cx),
        setup.dir.to_path_buf(),
        "out, where it is"
    );
    let cursor = cx.update(|_, cx| {
        let pane = files.read(cx).pane.read(cx);
        pane.cursor_entry().map(|entry| entry.name.clone())
    });
    assert_eq!(cursor.as_deref(), Some("a.zip"), "onto it");
    assert_eq!(
        *setup.mounts.unmounted.lock().unwrap(),
        std::slice::from_ref(&at),
        "and unmounted"
    );
    assert!(mount_of_a(&setup, cx).is_none());
    assert!(!at.exists(), "its directory gone too");
}

/// A file that is not named as an archive is no folder.
#[gpui::test]
fn a_plain_file_is_not_gone_into(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "plain", None);
    let files = the_pane(&setup, cx);
    cx.update(|_, cx| {
        let pane = files.read(cx).pane.clone();
        pane.update(cx, |pane, _| pane.put_cursor_on("notes"));
    });
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(crate::actions::files::EnterDirectory), cx)
    });
    cx.run_until_parked();
    assert_eq!(cwd_of(&files, cx), setup.dir.to_path_buf());
    assert!(mount_of_a(&setup, cx).is_none());
}

/// A layout keeps a pane in an archive at the path through it, and a layout
/// naming such a path mounts the archive and goes in.
#[gpui::test]
fn a_layout_keeps_and_finds_a_place_in_an_archive(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "layout", Some("a.zip/sub"));
    let files = the_pane(&setup, cx);
    let at = mount_of_a(&setup, cx).expect("mounted to start in");
    assert_eq!(cwd_of(&files, cx), at.join("sub"));
    assert_eq!(listed_names(&files, cx), ["deep.txt"]);

    let root = cx.update(|_, cx| setup.workspace.read(cx).layout_root(cx));
    let Some(crate::layout::Node::Tabs(group)) = root else {
        panic!("one group: {root:?}");
    };
    let crate::layout::Pane::Files { dir, .. } = &group.tabs[0].pane else {
        panic!("a file pane");
    };
    assert_eq!(*dir, setup.dir.join("a.zip/sub"), "through the archive");
}

/// In an archive there is no trash to move a file to: trashing says so and
/// leaves the file.
#[gpui::test]
fn a_file_in_an_archive_is_not_trashed(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "trash", None);
    let files = the_pane(&setup, cx);
    open(&files, setup.dir.join("a.zip"), cx);
    let at = mount_of_a(&setup, cx).expect("mounted");
    let inside = at.join("inside.txt");
    cx.update(|_, cx| {
        setup.workspace.update(cx, |workspace, cx| {
            workspace.trash_files(vec![inside.clone()], cx)
        })
    });
    cx.run_until_parked();
    assert!(inside.exists(), "still there");
    let notice = cx.update(|_, cx| {
        setup
            .workspace
            .read(cx)
            .notice
            .as_ref()
            .map(|notice| notice.text.to_string())
    });
    assert!(notice.is_some_and(|text| text.contains("delete it for good")));
}

/// A terminal that got where another pane asked it to says so, and the
/// archives are looked at again then: a mount no pane is in any more (the
/// terminal having been the last, and left as it was asked) is unmounted.
#[gpui::test]
fn a_terminal_arriving_where_it_was_asked_lets_an_archive_go(cx: &mut TestAppContext) {
    let (setup, cx) = set_up_with(
        cx,
        "arrived",
        None,
        ", { terminal = { dir = \"/\", shell = \"/bin/cat\" } }",
    );
    // Mounted with nothing in it, as when the terminal was the last inside
    // and has just been asked out.
    let archive = setup.dir.join("a.zip");
    let at = cx.update(|_, cx| {
        let archives = Archives::get(cx).expect("set up");
        let plan = archives.plan(&archive);
        crate::archives::mount(&*archives.mounter(), &plan).unwrap();
        let at = plan.at.clone();
        cx.global_mut::<Archives>().add(plan);
        at
    });
    let terminal = cx.update(|_, cx| {
        setup
            .workspace
            .read(cx)
            .all_panels(cx)
            .into_iter()
            .find_map(|panel| match panel {
                super::super::panel::Panel::Terminal(terminal) => Some(terminal),
                _ => None,
            })
            .expect("a terminal")
    });
    assert!(mount_of_a(&setup, cx).is_some());

    cx.update(|_, cx| {
        terminal.update(cx, |_, cx| cx.emit(super::super::terminal::TerminalArrived))
    });
    cx.run_until_parked();
    assert!(
        mount_of_a(&setup, cx).is_none(),
        "looked at again, and let go"
    );
    assert_eq!(*setup.mounts.unmounted.lock().unwrap(), [at]);
}
