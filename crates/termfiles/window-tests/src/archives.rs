//! A file pane going into an archive and out of it, through a mounter that
//! makes a directory in place of a FUSE mount (which a test cannot make).

use std::sync::{Arc, Mutex};

use super::*;
use termfiles_core::archives::{Archives, MountError, Mounter};
use termfiles_protocol::archives::Mount;
use termfiles_protocol::work::Command;

use termfiles_ui::work::Core;

/// Mounts by filling the mount's directory with what every archive here
/// holds, `inside.txt` and `sub/deep.txt`, or with what was in it when it was
/// last unmounted. Counts the mounts, and notes each unmount.
#[derive(Default)]
struct FakeMounts {
    mounted: Mutex<usize>,
    unmounted: Mutex<Vec<PathBuf>>,
}

impl Mounter for FakeMounts {
    fn mount(&self, _archive: &Path, at: &Path, _read_only: bool) -> Result<(), MountError> {
        let empty = std::fs::read_dir(at).unwrap().next().is_none();
        assert!(empty, "mounted over the mount before, not closed yet");
        if written(at).exists() {
            std::fs::rename(written(at), at).unwrap();
        } else {
            std::fs::create_dir_all(at.join("sub")).unwrap();
            std::fs::write(at.join("inside.txt"), "").unwrap();
            std::fs::write(at.join("sub/deep.txt"), "").unwrap();
        }
        *self.mounted.lock().unwrap() += 1;
        Ok(())
    }

    fn unmount(&self, at: &Path, _lazy: bool) -> Result<(), String> {
        // What was mounted goes, leaving the empty directory a mount was on.
        std::fs::rename(at, written(at)).unwrap();
        std::fs::create_dir(at).unwrap();
        self.unmounted.lock().unwrap().push(at.to_path_buf());
        Ok(())
    }
}

/// What was in the archive mounted at `at` when it was unmounted.
fn written(at: &Path) -> PathBuf {
    at.with_extension("written")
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
    cx.update(|cx| install_core(Some(Archives::new(root, mounts.clone())), cx));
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
    cx.update(|_, cx| mount_of(archive, cx).map(|mount| mount.at))
}

/// The mount of `archive`, if it is mounted.
fn mount_of(archive: PathBuf, cx: &App) -> Option<Mount> {
    Core::get(cx).ask(|answer| Command::MountOf(archive, answer))
}

/// Open the file at `path` in the pane, as Enter does.
fn open(files: &Entity<FilesPanel>, path: PathBuf, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        files.update(cx, |files, cx| {
            files.open_path(path, termfiles_files_protocol::Kind::File, window, cx)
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
    let header = cx.update(|_, cx| files.read(cx).pane.read(cx).state().display_path());
    assert_eq!(header, setup.dir.join("a.zip").display().to_string());

    cx.update(|window, cx| {
        window.dispatch_action(Box::new(termfiles_ui::actions::files::GoToParent), cx)
    });
    cx.run_until_parked();
    assert_eq!(
        cwd_of(&files, cx),
        setup.dir.to_path_buf(),
        "out, where it is"
    );
    let cursor = cx.update(|_, cx| {
        let pane = files.read(cx).pane.read(cx).state();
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
        pane.update(cx, |pane, cx| {
            pane.send(
                termfiles_files_protocol::Command::PutCursorOn("notes".to_string()),
                cx,
            )
        });
    });
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(termfiles_ui::actions::files::EnterDirectory), cx)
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
    let Some(termfiles_protocol::layout::Node::Tabs(group)) = root else {
        panic!("one group: {root:?}");
    };
    let termfiles_protocol::layout::Pane::Files { dir, .. } =
        &group.tabs[0].pane().expect("a pane").pane
    else {
        panic!("a file pane");
    };
    assert_eq!(
        dir.start(&[], home()),
        setup.dir.join("a.zip/sub"),
        "through the archive"
    );
}

/// In an archive there is no trash to move a file to: trashing reports that and
/// leaves the file.
#[gpui::test]
fn a_file_in_an_archive_is_not_trashed(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "trash", None);
    let files = the_pane(&setup, cx);
    open(&files, setup.dir.join("a.zip"), cx);
    let at = mount_of_a(&setup, cx).expect("mounted");
    let inside = at.join("inside.txt");
    cx.update(|window, cx| {
        setup.workspace.update(cx, |workspace, cx| {
            workspace.trash_files(vec![inside.clone()], window, cx)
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
    assert!(notice.is_some_and(|text| text.contains("delete it permanently")));
}

/// A terminal that got where another pane asked it to reports it, and the
/// archives are looked at again then: a mount no pane is in any more (the
/// terminal having been the last, and left as it was asked) is unmounted.
#[gpui::test]
fn a_terminal_arriving_where_it_was_asked_lets_an_archive_go(cx: &mut TestAppContext) {
    let (setup, cx) = set_up_with(
        cx,
        "arrived",
        None,
        ", { terminal = { dir = \"/\", shell = \"@cat@\" } }",
    );
    // Mounted with nothing in it, as when the terminal was the last inside
    // and has just been asked out.
    let archive = setup.dir.join("a.zip");
    let at = cx.update(|_, cx| {
        let mount = Core::get(cx).ask(|answer| Command::Mount {
            archive,
            remember: false,
            answer,
        });
        mount.expect("mounted").at
    });
    let terminal = terminals(&setup.workspace, cx).remove(0);
    assert!(mount_of_a(&setup, cx).is_some());

    cx.update(|_, cx| {
        terminal.update(cx, |_, cx| {
            cx.emit(termfiles_ui::panels::terminal::TerminalArrived)
        })
    });
    cx.run_until_parked();
    assert!(
        mount_of_a(&setup, cx).is_none(),
        "looked at again, and unmounted"
    );
    assert_eq!(*setup.mounts.unmounted.lock().unwrap(), [at]);
}

/// [`set_up`], with `[confirm] archive` on.
fn set_up_asking<'a>(cx: &'a mut TestAppContext, test: &str) -> (Setup, &'a mut VisualTestContext) {
    cx.update(|cx| {
        termfiles_ui::settings::install(
            cx,
            termfiles_ui::settings::Settings {
                confirm: termfiles_ui::settings::ConfirmSettings {
                    archive: true,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
    });
    set_up(cx, test, None)
}

/// Go into `a.zip` in the pane, and give back its mount.
fn go_in(setup: &Setup, files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> PathBuf {
    open(files, setup.dir.join("a.zip"), cx);
    mount_of_a(setup, cx).expect("mounted")
}

fn go_up(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.dispatch_action(Box::new(termfiles_ui::actions::files::GoToParent), cx)
    });
    cx.run_until_parked();
}

/// The rows of the question the palette asks, if it is open.
fn asked(setup: &Setup, cx: &mut VisualTestContext) -> Option<Vec<String>> {
    cx.update(|_, cx| {
        let palette = setup.workspace.read(cx).palette()?;
        Some(palette.titles(cx))
    })
}

fn answer(setup: &Setup, row: usize, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        setup
            .workspace
            .update(cx, |w, cx| w.run_palette(row, window, cx))
    });
    cx.run_until_parked();
}

/// With `[confirm] archive`, an archive left as it was is unmounted unasked.
#[gpui::test]
fn an_unchanged_archive_is_unmounted_unasked(cx: &mut TestAppContext) {
    let (setup, cx) = set_up_asking(cx, "ask-unchanged");
    let files = the_pane(&setup, cx);
    go_in(&setup, &files, cx);
    go_up(cx);
    assert_eq!(asked(&setup, cx), None);
    assert!(mount_of_a(&setup, cx).is_none(), "unmounted");
}

/// A changed one is asked about on leaving, and stays mounted until the
/// answer: here, to write it back.
#[gpui::test]
fn a_changed_archive_is_asked_about_and_written_back(cx: &mut TestAppContext) {
    let (setup, cx) = set_up_asking(cx, "ask-write");
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    std::fs::write(at.join("inside.txt"), "changed").unwrap();
    go_up(cx);

    let rows = asked(&setup, cx).expect("asked");
    assert_eq!(rows[0], "Write the changes back into a.zip");
    assert!(mount_of_a(&setup, cx).is_some(), "not yet");
    answer(&setup, 0, cx);
    assert!(mount_of_a(&setup, cx).is_none());
    assert_eq!(*setup.mounts.unmounted.lock().unwrap(), [at]);
}

/// Discarding the changes puts back the archive from before, which
/// archivemount leaves as `<name>.orig` on writing it back.
#[gpui::test]
fn discarding_the_changes_puts_the_archive_back(cx: &mut TestAppContext) {
    let (setup, cx) = set_up_asking(cx, "ask-discard");
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    std::fs::create_dir(at.join("new")).unwrap();
    go_up(cx);
    assert!(asked(&setup, cx).is_some());

    // As archivemount does on the unmount to come.
    let archive = setup.dir.join("a.zip");
    std::fs::write(setup.dir.join("a.zip.orig"), "before").unwrap();
    std::fs::write(&archive, "after").unwrap();
    answer(&setup, 1, cx);
    assert!(mount_of_a(&setup, cx).is_none());
    assert_eq!(std::fs::read_to_string(&archive).unwrap(), "before");
    assert!(!setup.dir.join("a.zip.orig").exists());
}

/// Kept open, it is not asked about again until it is entered and left
/// once more.
#[gpui::test]
fn a_changed_archive_kept_open_is_asked_about_the_next_time_it_is_left(cx: &mut TestAppContext) {
    let (setup, cx) = set_up_asking(cx, "ask-keep");
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    std::fs::write(at.join("inside.txt"), "changed").unwrap();
    go_up(cx);
    answer(&setup, 2, cx);
    assert_eq!(asked(&setup, cx), None, "not asked again at once");
    assert!(mount_of_a(&setup, cx).is_some(), "kept");

    go_in(&setup, &files, cx);
    assert_eq!(asked(&setup, cx), None);
    go_up(cx);
    assert!(asked(&setup, cx).is_some(), "asked again");
}

/// Another question asked over the one about a changed archive leaves it
/// unanswered, which keeps the archive open: it is asked about again the next
/// time it is left.
#[gpui::test]
fn a_question_asked_over_the_one_about_an_archive_keeps_it_open(cx: &mut TestAppContext) {
    let (setup, cx) = set_up_asking(cx, "ask-over");
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    std::fs::write(at.join("inside.txt"), "changed").unwrap();
    go_up(cx);
    assert!(asked(&setup, cx).is_some());
    cx.update(|window, cx| {
        setup.workspace.update(cx, |workspace, cx| {
            workspace.ask_layout_name(window, cx);
            workspace.close_palette(window, cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(asked(&setup, cx), None, "not asked again at once");
    assert!(mount_of_a(&setup, cx).is_some(), "kept");

    go_in(&setup, &files, cx);
    go_up(cx);
    assert!(asked(&setup, cx).is_some(), "asked again");
}

/// In a terminal (a real `sh`, at the top of `a.zip`'s mount), `cd ..`,
/// with `[terminal] cd-up-to-archive-dir` as given: where the shell is then
/// asked to go, if anywhere.
fn up_from_the_top_in_a_terminal(
    cx: &mut TestAppContext,
    test: &str,
    cd_up_to_archive_dir: bool,
) -> (PathBuf, Option<PathBuf>) {
    cx.update(|cx| {
        termfiles_ui::settings::install(
            cx,
            termfiles_ui::settings::Settings {
                terminal: termfiles_ui::settings::TerminalSettings {
                    cd_up_to_archive_dir,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
    });
    // Read by hand, not by the terminal's loop: see `READ_BY_HAND`.
    termfiles_ui::panels::terminal::READ_BY_HAND.set(true);
    let (setup, cx) = set_up_with(cx, test, None, ", { terminal = { shell = \"@sh@\" } }");
    cx.executor().allow_parking();
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    let terminal = terminals(&setup.workspace, cx).remove(0);
    cx.update(|_, cx| terminal.update(cx, |terminal, cx| terminal.shell_ready(cx)));
    let typed = |text: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            terminal.update(cx, |terminal, cx| {
                terminal.pane.update(cx, |pane, cx| {
                    pane.send(
                        termfiles_terminal_protocol::Command::TypeText(text.into()),
                        cx,
                    )
                })
            })
        })
    };
    // Where the terminal has seen its shell go: a move is noticed on the
    // output that follows it (its prompt), read here.
    let noticed = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            terminal.update(cx, |terminal, cx| {
                terminal.read_by_hand(cx);
                terminal.noticed_cwd().map(Path::to_path_buf)
            })
        })
    };
    typed(&format!("cd '{}'\n", at.display()), cx);
    wait_until("in the mount", cx, |cx| noticed(cx).as_ref() == Some(&at));
    typed("cd ..\n", cx);
    let mounts = at.parent().unwrap().to_path_buf();
    // The ask, if any, is made as the move is noticed.
    wait_until("up", cx, |cx| noticed(cx).as_ref() == Some(&mounts));
    let asked = cx.update(|_, cx| terminal.update(cx, |terminal, _| terminal.take_cd()));
    termfiles_ui::panels::terminal::READ_BY_HAND.set(false);
    (setup.dir.to_path_buf(), asked)
}

/// `cd ..` at the top of an archive, in a terminal, lands where the mounts
/// are; the shell is asked on to where the archive is.
#[gpui::test]
fn up_from_an_archive_in_a_terminal_goes_on_to_where_it_is(cx: &mut TestAppContext) {
    let (dir, asked) = up_from_the_top_in_a_terminal(cx, "terminal-up", true);
    assert_eq!(asked, Some(dir), "where a.zip is");
}

/// With `[terminal] cd-up-to-archive-dir = false`, it stays where it lands.
#[gpui::test]
fn up_from_an_archive_can_be_left_where_it_lands(cx: &mut TestAppContext) {
    let (_, asked) = up_from_the_top_in_a_terminal(cx, "terminal-up-off", false);
    assert_eq!(asked, None);
}

/// Two panes going into an archive while it is being mounted wait on the
/// one mount, and both go in; while it is mounted, the window shows that.
#[gpui::test]
fn panes_going_in_while_it_mounts_share_the_mount(cx: &mut TestAppContext) {
    let (setup, cx) = set_up_with(cx, "share", None, ", { files = { dir = \"/\" } }");
    let panes = file_panels(&setup.workspace, cx);
    let archive = setup.dir.join("a.zip");
    let notice = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            let workspace = setup.workspace.read(cx);
            workspace
                .notice
                .as_ref()
                .map(|notice| notice.text.to_string())
        })
    };
    cx.update(|window, cx| {
        for pane in &panes {
            pane.update(cx, |files, cx| {
                files.open_path(
                    archive.clone(),
                    termfiles_files_protocol::Kind::File,
                    window,
                    cx,
                );
            });
        }
    });
    assert_eq!(notice(cx).as_deref(), Some("Opening a.zip…"));
    cx.run_until_parked();

    let at = mount_of_a(&setup, cx).expect("mounted");
    assert_eq!(*setup.mounts.mounted.lock().unwrap(), 1, "once");
    for pane in &panes {
        assert_eq!(cwd_of(pane, cx), at, "both in");
    }
    assert_eq!(notice(cx), None, "and the notice gone");
}

/// A pane moved elsewhere while the archive is mounted stays where it went,
/// and the mount no one went into is unmounted.
#[gpui::test]
fn a_pane_that_moved_on_is_not_pulled_in(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "moved-on", None);
    let files = the_pane(&setup, cx);
    let elsewhere = std::path::PathBuf::from("/");
    cx.update(|window, cx| {
        files.update(cx, |files, cx| {
            let archive = setup.dir.join("a.zip");
            files.open_path(archive, termfiles_files_protocol::Kind::File, window, cx);
            files.navigate_to(elsewhere.clone(), cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(cwd_of(&files, cx), elsewhere, "where it went");
    assert!(mount_of_a(&setup, cx).is_none(), "unmounted");
    assert_eq!(setup.mounts.unmounted.lock().unwrap().len(), 1);
}

/// A file with no extension and a zip inside is entered; one whose
/// extension names another type (an `.epub`, a zip too) is opened as itself.
#[gpui::test]
fn an_archive_without_an_extension_is_told_by_what_is_in_it(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "by-content", None);
    // Handed to an opener that is not there: nothing is launched, and the
    // notice says it was handed over.
    cx.update(|_, cx| {
        let mut settings = termfiles_ui::settings::get(cx).clone();
        settings.files.opener = "termfiles-no-such-opener".into();
        termfiles_ui::settings::install(cx, settings);
    });
    std::fs::write(setup.dir.join("bundle"), b"PK\x03\x04").unwrap();
    std::fs::write(setup.dir.join("book.epub"), b"PK\x03\x04").unwrap();
    let files = the_pane(&setup, cx);
    let mounted_for = |name: &str, cx: &mut VisualTestContext| {
        let archive = setup.dir.join(name);
        cx.update(|_, cx| mount_of(archive, cx))
    };

    open(&files, setup.dir.join("book.epub"), cx);
    assert!(mounted_for("book.epub", cx).is_none(), "opened as a file");
    let said = cx.update(|_, cx| {
        let workspace = setup.workspace.read(cx);
        workspace
            .notice
            .as_ref()
            .map(|notice| notice.text.to_string())
    });
    assert!(
        said.as_deref()
            .is_some_and(|said| said.starts_with("cannot open book.epub")),
        "{said:?}"
    );
    open(&files, setup.dir.join("bundle"), cx);
    let mount = mounted_for("bundle", cx).expect("entered");
    assert_eq!(cwd_of(&files, cx), mount.at);
}

/// Right-click `name`'s file row and pick the third item of the menu (the
/// one after Open With… and Open in Preview).
fn third_menu_item_on(setup: &Setup, name: &str, cx: &mut VisualTestContext) {
    let row: &'static str = format!("file-row {}", setup.dir.join(name).display()).leak();
    let at = cx.debug_bounds(row).expect("its row").center();
    cx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    cx.run_until_parked();
    cx.simulate_keystrokes("down down down enter");
    cx.run_until_parked();
}

/// The menu offers Open as Folder for a file with an archive inside,
/// whatever its extension, and it goes in; a plain file is not offered it
/// (the third item is then Copy).
#[gpui::test]
fn open_as_folder_goes_into_an_archive_named_as_something_else(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "open-as-folder", None);
    std::fs::write(setup.dir.join("book.epub"), b"PK\x03\x04").unwrap();
    let files = the_pane(&setup, cx);
    cx.update(|_, cx| files.update(cx, |files, cx| files.reload(cx)));
    cx.run_until_parked();
    let mounted_for = |name: &str, cx: &mut VisualTestContext| {
        let archive = setup.dir.join(name);
        cx.update(|_, cx| mount_of(archive, cx))
    };

    third_menu_item_on(&setup, "notes", cx);
    assert_eq!(cwd_of(&files, cx), setup.dir.to_path_buf(), "not offered");

    third_menu_item_on(&setup, "book.epub", cx);
    let mount = mounted_for("book.epub", cx).expect("entered");
    assert_eq!(cwd_of(&files, cx), mount.at);
}

/// In an archive the crumbs go through it: the `>` after its own lists the
/// folders in its mount, and the one of the directory it is in leads out.
#[gpui::test]
fn the_crumbs_go_through_an_archive(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "crumbs", None);
    let files = the_pane(&setup, cx);
    open(&files, setup.dir.join("a.zip"), cx);
    let at = mount_of_a(&setup, cx).expect("mounted");
    cx.update(|_, cx| files.update(cx, |files, cx| files.navigate_to(at.join("sub"), cx)));
    redraw(cx);
    let click = |selector: String, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(selector.clone().leak()).expect("drawn");
        cx.simulate_click(bounds.center(), Modifiers::none());
        redraw(cx);
        cx.update(|_, cx| files.read(cx).listed_places(cx))
    };
    let archive = setup.dir.join("a.zip");
    let listed = click(format!("after {}", archive.display()), cx);
    assert_eq!(listed.unwrap(), ["sub"]);
    click(format!("place {}", at.join("sub").display()), cx);
    click(format!("crumb {}", archive.display()), cx);
    assert_eq!(cwd_of(&files, cx), at);
    click(format!("crumb {}", setup.dir.display()), cx);
    assert_eq!(cwd_of(&files, cx), setup.dir.to_path_buf());
}

fn copy(setup: &Setup, path: PathBuf, cut: bool, cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        setup.workspace.update(cx, |workspace, cx| {
            workspace.copy_files(vec![path], cut, cx)
        })
    });
}

/// Paste into `into`, a directory made for it beside the archive.
fn paste(setup: &Setup, into: &str, cx: &mut VisualTestContext) -> PathBuf {
    let into = setup.dir.join(into);
    std::fs::create_dir_all(&into).unwrap();
    cx.update(|window, cx| {
        setup.workspace.update(cx, |workspace, cx| {
            workspace.paste_files(into.clone(), window, cx)
        })
    });
    into
}

fn noticed(setup: &Setup, cx: &mut VisualTestContext) -> String {
    cx.update(|_, cx| {
        let notice = setup.workspace.read(cx).notice.as_ref();
        notice.map_or_else(String::new, |notice| notice.text.to_string())
    })
}

/// What is copied in an archive pastes once no pane is in it: the archive is
/// opened again for it, and closed after.
#[gpui::test]
fn a_file_copied_in_an_archive_pastes_after_leaving_it(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "copy-out", None);
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    std::fs::write(at.join("inside.txt"), "hello").unwrap();
    copy(&setup, at.join("inside.txt"), false, cx);
    go_up(cx);
    assert!(mount_of_a(&setup, cx).is_none(), "closed on leaving");

    for into in ["one", "two"] {
        let into = paste(&setup, into, cx);
        cx.run_until_parked();
        let pasted = std::fs::read_to_string(into.join("inside.txt")).expect("pasted");
        assert_eq!(pasted, "hello");
        assert!(mount_of_a(&setup, cx).is_none(), "closed again");
    }
    assert!(written(&at).join("inside.txt").exists(), "still in it");
}

/// A cut one moves out of the archive.
#[gpui::test]
fn a_file_cut_in_an_archive_moves_out_of_it(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "cut-out", None);
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    copy(&setup, at.join("sub"), true, cx);
    go_up(cx);
    assert!(written(&at).join("sub").exists(), "in it until pasted");

    let into = paste(&setup, "into", cx);
    cx.run_until_parked();
    assert!(into.join("sub/deep.txt").exists());
    assert!(mount_of_a(&setup, cx).is_none(), "closed again");
    assert!(!written(&at).join("sub").exists(), "gone from it");
}

/// With `[confirm] archive`, what a cut changed in it is asked about.
#[gpui::test]
fn writing_back_a_cut_from_an_archive_is_asked_about(cx: &mut TestAppContext) {
    let (setup, cx) = set_up_asking(cx, "cut-ask");
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    copy(&setup, at.join("inside.txt"), true, cx);
    go_up(cx);
    assert_eq!(asked(&setup, cx), None, "nothing changed yet");
    paste(&setup, "into", cx);
    cx.run_until_parked();
    let rows = asked(&setup, cx).expect("asked");
    assert_eq!(rows[0], "Write the changes back into a.zip");
}

/// Pasted as soon as the archive is left, it waits for it to be closed, which
/// writes its file, before opening it again.
#[gpui::test(iterations = 100)]
fn a_paste_waits_for_the_archive_to_be_closed(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "still-closing", None);
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    copy(&setup, at.join("inside.txt"), false, cx);
    cx.update(|window, cx| {
        files.update(cx, |files, cx| files.leave_archive(cx));
        setup.workspace.update(cx, |workspace, cx| {
            workspace.release_archives(window, cx);
        });
    });
    assert!(mount_of_a(&setup, cx).is_none(), "being closed");
    let into = paste(&setup, "into", cx);
    cx.run_until_parked();
    assert!(into.join("inside.txt").exists());
    assert!(mount_of_a(&setup, cx).is_none());
    assert_eq!(*setup.mounts.mounted.lock().unwrap(), 2);
    assert_eq!(setup.mounts.unmounted.lock().unwrap().len(), 2);
}

/// An archive left while a file is copied out of it is closed only then.
#[gpui::test(iterations = 20)]
fn an_archive_stays_open_while_it_is_copied_from(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "copying", None);
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    copy(&setup, at.join("inside.txt"), false, cx);
    let into = paste(&setup, "into", cx);
    cx.update(|window, cx| {
        files.update(cx, |files, cx| files.leave_archive(cx));
        setup.workspace.update(cx, |workspace, cx| {
            workspace.release_archives(window, cx);
        });
    });
    assert!(mount_of_a(&setup, cx).is_some(), "still open");
    cx.run_until_parked();
    assert!(into.join("inside.txt").exists());
    assert!(mount_of_a(&setup, cx).is_none(), "then closed");
}

/// A paste that is asked about and cancelled closes the archive again.
#[gpui::test]
fn a_cancelled_paste_closes_the_archive_again(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "cancelled", None);
    cx.update(|_, cx| {
        let mut settings = termfiles_ui::settings::get(cx).clone();
        settings.confirm.copy = true;
        termfiles_ui::settings::install(cx, settings);
    });
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    copy(&setup, at.join("inside.txt"), false, cx);
    go_up(cx);
    let into = paste(&setup, "into", cx);
    cx.run_until_parked();
    assert!(asked(&setup, cx).is_some());
    assert!(mount_of_a(&setup, cx).is_some(), "open while it is asked");
    answer(&setup, 1, cx);
    assert!(mount_of_a(&setup, cx).is_none());
    assert!(!into.join("inside.txt").exists());
}

/// Nothing can be taken out of an archive that cannot be written, so a cut
/// there is copied, and says so.
#[gpui::test]
fn a_cut_in_a_read_only_archive_is_copied(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "read-only", None);
    let archive = setup.dir.join("b.rar");
    std::fs::write(&archive, "").unwrap();
    let files = the_pane(&setup, cx);
    open(&files, archive.clone(), cx);
    let at = cx.update(|_, cx| mount_of(archive, cx)).expect("in it").at;
    copy(&setup, at.join("inside.txt"), true, cx);
    go_up(cx);
    let into = paste(&setup, "into", cx);
    cx.run_until_parked();
    assert_eq!(
        noticed(&setup, cx),
        "b.rar cannot be changed: copying, not moving"
    );
    assert!(into.join("inside.txt").exists());
    assert!(written(&at).join("inside.txt").exists());
}

/// What is gone since it was copied, the file or the whole archive, is said.
#[gpui::test]
fn a_paste_of_what_is_gone_from_an_archive_says_so(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "gone", None);
    let files = the_pane(&setup, cx);
    let at = go_in(&setup, &files, cx);
    copy(&setup, at.join("inside.txt"), false, cx);
    go_up(cx);

    std::fs::remove_file(written(&at).join("inside.txt")).unwrap();
    paste(&setup, "into", cx);
    cx.run_until_parked();
    let said = noticed(&setup, cx);
    assert!(
        said.starts_with("cannot paste: ") && said.ends_with("a.zip/inside.txt is no longer there"),
        "{said}"
    );
    assert!(mount_of_a(&setup, cx).is_none(), "closed again");

    std::fs::remove_file(setup.dir.join("a.zip")).unwrap();
    paste(&setup, "into", cx);
    cx.run_until_parked();
    let said = noticed(&setup, cx);
    assert_eq!(said, "cannot paste: a.zip: it is no longer there");
}

/// An archive inside another, both left at once, is closed first: it is
/// written into the other one.
#[gpui::test(iterations = 100)]
fn an_archive_in_another_is_closed_before_it(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "both-left", None);
    let files = the_pane(&setup, cx);
    let outer = go_in(&setup, &files, cx);
    let archive = outer.join("inner.zip");
    std::fs::write(&archive, "").unwrap();
    open(&files, archive.clone(), cx);
    let inner = cwd_of(&files, cx);
    let away = setup.dir.to_path_buf();
    cx.update(|window, cx| {
        files.update(cx, |files, cx| files.navigate_to(away, cx));
        setup.workspace.update(cx, |workspace, cx| {
            workspace.release_archives(window, cx);
            workspace.release_archives(window, cx);
        });
    });
    cx.run_until_parked();
    assert_eq!(*setup.mounts.unmounted.lock().unwrap(), [inner, outer]);
}

/// From an archive inside another, both are opened again, and both closed.
#[gpui::test]
fn a_file_cut_in_an_archive_in_another_moves_out(cx: &mut TestAppContext) {
    let (setup, cx) = set_up(cx, "nested", None);
    let files = the_pane(&setup, cx);
    let outer = go_in(&setup, &files, cx);
    let archive = outer.join("inner.zip");
    std::fs::write(&archive, "").unwrap();
    open(&files, archive.clone(), cx);
    let inner = cx
        .update(|_, cx| mount_of(archive.clone(), cx))
        .expect("in the inner one")
        .at;
    copy(&setup, inner.join("inside.txt"), true, cx);
    go_up(cx);
    go_up(cx);
    assert_eq!(setup.mounts.unmounted.lock().unwrap().len(), 2);

    let into = paste(&setup, "into", cx);
    cx.run_until_parked();
    assert!(into.join("inside.txt").exists());
    assert!(!written(&inner).join("inside.txt").exists());
    let unmounted = setup.mounts.unmounted.lock().unwrap();
    assert_eq!(unmounted[2..], [inner, outer], "the inner one first");
}
