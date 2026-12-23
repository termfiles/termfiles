//! Dragging a file pane's row onto another file pane: moved there, or
//! copied with Ctrl, and never written over.

use super::*;
use std::fs;

/// Directories `a` (with `a/note` in it) and `b/sub`, for one test.
pub struct Scratch(TempDir);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let dir = TempDir::new(&format!("drop-{name}"));
        fs::create_dir_all(dir.join("a")).unwrap();
        fs::create_dir_all(dir.join("b/sub")).unwrap();
        fs::write(dir.join("a/note"), "hi").unwrap();
        Self(dir)
    }

    pub fn path(&self, rest: &str) -> PathBuf {
        self.0.join(rest)
    }

    /// A file pane on `a` beside one on `b`.
    pub fn layout(&self) -> String {
        format!(
            r#"
            version = 1
            [root]
            split = "horizontal"
            children = [
              {{ tabs = [{{ files = {{ dir = "{}" }} }}] }},
              {{ tabs = [{{ files = {{ dir = "{}" }} }}] }},
            ]
            "#,
            self.path("a").display(),
            self.path("b").display()
        )
    }
}

/// Drag what `from` draws onto what `to` draws, `modifiers` held.
/// (`debug_bounds` takes only a `'static` selector, and these are made
/// from the test's paths, so they are leaked.)
pub fn drag(from: String, to: String, modifiers: Modifiers, cx: &mut VisualTestContext) {
    let (from, to): (&'static str, &'static str) = (from.leak(), to.leak());
    let from = cx.debug_bounds(from).expect("the dragged row").center();
    let to = cx.debug_bounds(to).expect("the drop target").center();
    cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
    cx.simulate_mouse_move(to, Some(MouseButton::Left), modifiers);
    cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
    cx.run_until_parked();
}

/// The names the file pane on `dir` lists.
pub fn listed(
    workspace: &Entity<Workspace>,
    dir: &Path,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let files = files_on(workspace, dir, cx);
    listed_names(&files, cx)
}

pub fn notice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_window, cx| {
        workspace
            .read(cx)
            .notice
            .as_ref()
            .map(|notice| notice.text.to_string())
    })
}

#[gpui::test]
fn a_file_dropped_on_another_pane_moves_there(cx: &mut TestAppContext) {
    let dir = Scratch::new("move");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());

    drag(
        format!("file-row {}", dir.path("a/note").display()),
        format!("files-header {}", dir.path("b").display()),
        Modifiers::none(),
        cx,
    );

    assert!(!dir.path("a/note").exists());
    assert_eq!(fs::read_to_string(dir.path("b/note")).unwrap(), "hi");
    assert_eq!(listed(&workspace, &dir.path("a"), cx), Vec::<String>::new());
    assert_eq!(listed(&workspace, &dir.path("b"), cx), ["sub", "note"]);
}

#[gpui::test]
fn ctrl_copies_into_the_directory_row_under_the_pointer(cx: &mut TestAppContext) {
    let dir = Scratch::new("copy");
    let (_workspace, _, cx) = workspace_from(cx, &dir.layout());

    drag(
        format!("file-row {}", dir.path("a/note").display()),
        format!("file-row {}", dir.path("b/sub").display()),
        Modifiers::control(),
        cx,
    );

    assert!(dir.path("a/note").exists(), "a copy leaves the original");
    assert_eq!(fs::read_to_string(dir.path("b/sub/note")).unwrap(), "hi");
    assert!(
        !dir.path("b/note").exists(),
        "the row took it, not the pane"
    );
}

#[gpui::test]
fn every_selected_row_goes_with_the_one_dragged(cx: &mut TestAppContext) {
    let dir = Scratch::new("many");
    fs::write(dir.path("a/other"), "").unwrap();
    fs::write(dir.path("a/stays"), "").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let row =
        |name: &str| -> &'static str { format!("file-row {}", dir.path(name).display()).leak() };

    // "note" is selected as the first row; Ctrl+click adds "other".
    let other = cx.debug_bounds(row("a/other")).expect("the row").center();
    cx.simulate_click(other, Modifiers::control());
    drag(
        row("a/note").to_string(),
        format!("files-header {}", dir.path("b").display()),
        Modifiers::none(),
        cx,
    );

    assert_eq!(listed(&workspace, &dir.path("a"), cx), ["stays"]);
    assert_eq!(
        listed(&workspace, &dir.path("b"), cx),
        ["sub", "note", "other"]
    );
}

#[gpui::test]
fn a_dragged_row_is_held_by_its_previews_bottom_right_corner(cx: &mut TestAppContext) {
    let dir = Scratch::new("preview");
    let (_workspace, _, cx) = workspace_from(cx, &dir.layout());
    let row: &'static str = format!("file-row {}", dir.path("a/note").display()).leak();
    let row = cx.debug_bounds(row).expect("the row");
    // Near the row's right end and above its middle; at its very left,
    // nearer than the label is wide, and below its middle; and pressed
    // there with the window then moving under the pointer (as niri scrolls
    // a window it focuses into view), so that the drag begins above and
    // left of the row.
    let cases = [
        (row.right() - px(8.0), -5.0, (3.0, 4.0)),
        (row.left() + px(4.0), 5.0, (3.0, 4.0)),
        (row.left() + px(4.0), 0.0, (-6.0, -80.0)),
    ];
    for (x, down, (moved_x, moved_y)) in cases {
        let from = gpui::point(x, row.center().y + px(down));
        // Well inside the window, where all of the label fits up and left.
        let to = gpui::point(px(300.0), row.bottom() + px(120.0));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        // A drag begins a few pixels from the press, as a hand makes it, or
        // where the pointer jumped to.
        let begun = from + gpui::point(px(moved_x), px(moved_y));
        cx.simulate_mouse_move(begun, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        cx.run_until_parked();
        let preview = cx.debug_bounds("drag-preview").expect("the preview drawn");
        // At its label's bottom right corner, across the 10 px padding from
        // the card's: never over the label.
        let (in_from_right, in_from_bottom) = (preview.right() - to.x, preview.bottom() - to.y);
        assert!(
            (in_from_right - px(10.0)).abs() < px(1.0)
                && (in_from_bottom - px(10.0)).abs() < px(1.0),
            "held {in_from_right:?} in from its right, {in_from_bottom:?} from its bottom: {preview:?}, pointer {to:?}"
        );
        // The file's icon, at the card's left inside its padding.
        let icon = cx
            .debug_bounds("drag-preview-icon")
            .expect("the preview's icon");
        assert!(
            preview.contains(&icon.origin)
                && (icon.left() - preview.left() - px(10.0)).abs() < px(2.0),
            "{icon:?} in {preview:?}"
        );
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }
}

/// Press and release the left button twice on what `selector` draws, as
/// a double click.
fn double_click(selector: String, cx: &mut VisualTestContext) {
    let at = cx.debug_bounds(selector.leak()).expect("the row").center();
    for click_count in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count,
        });
    }
    cx.run_until_parked();
}

#[gpui::test]
fn double_clicking_a_directory_goes_into_it(cx: &mut TestAppContext) {
    let dir = Scratch::new("into");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    double_click(format!("file-row {}", dir.path("b/sub").display()), cx);
    assert_eq!(
        listed(&workspace, &dir.path("b/sub"), cx),
        Vec::<String>::new(),
        "the pane on b is in b/sub"
    );
    assert_eq!(notice(&workspace, cx), None);
}

/// A file is handed to the opener; one that cannot be started (or
/// that fails) says why, in the corner.
#[gpui::test]
fn a_file_that_cannot_be_opened_says_why(cx: &mut TestAppContext) {
    let dir = Scratch::new("open");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    cx.update(|_window, cx| {
        let mut settings = termfiles_ui::settings::get(cx).clone();
        settings.files.opener = "termfiles-no-such-opener --flag".into();
        termfiles_ui::settings::install(cx, settings);
    });
    double_click(format!("file-row {}", dir.path("a/note").display()), cx);
    let said = notice(&workspace, cx).expect("a notice");
    assert!(
        said.starts_with("cannot open note: termfiles-no-such-opener:"),
        "{said}"
    );
}

/// Open With… offers the applications, the default first and the
/// others after; the row chosen runs with the file, and one that cannot
/// start says why.
#[gpui::test]
fn open_with_runs_the_application_chosen(cx: &mut TestAppContext) {
    use termfiles_protocol::apps::{Choices, DesktopApp};
    let dir = Scratch::new("with");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let copied = dir.path("b/copied");
    let choices = Choices {
        file_type: Some("text/plain".into()),
        for_type: vec![DesktopApp::new(
            "missing.desktop",
            "Missing",
            "termfiles-no-such-app %f",
            &["text/plain"],
        )],
        has_default: true,
        others: vec![DesktopApp::new(
            "copy.desktop",
            "Copy",
            &format!("cp %f \"{}\"", copied.display()),
            &[],
        )],
    };
    let offer = |cx: &mut VisualTestContext| {
        let (note, choices) = (dir.path("a/note"), choices.clone());
        let from = pane_on(&workspace, &dir.path("a"), cx);
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| {
                workspace.offer_apps(note, from, choices, window, cx);
            })
        });
    };
    let choose = |row: usize, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run_palette(row, window, cx));
        });
        cx.run_until_parked();
    };

    offer(cx);
    let (titles, icons) = cx.update(|_window, cx| {
        let palette = workspace.read(cx).palette().expect("the palette");
        (palette.titles(cx), palette.icons(cx))
    });
    assert_eq!(titles, ["Missing (default)", "Other: Copy"]);
    assert_eq!(icons, [Some(None), Some(None)], "an icon column, no icons");
    choose(1, cx);
    wait_until("the application running", cx, |_| copied.exists());
    assert_eq!(fs::read_to_string(&copied).unwrap(), "hi");

    offer(cx);
    choose(0, cx);
    let said = notice(&workspace, cx).expect("a notice");
    assert!(
        said.starts_with("cannot open note: termfiles-no-such-app:"),
        "{said}"
    );
}

/// The id of the file pane on `dir`.
fn pane_on(workspace: &Entity<Workspace>, dir: &Path, cx: &mut VisualTestContext) -> EntityId {
    files_on(workspace, dir, cx).entity_id()
}

/// An application that runs in a terminal opens in a terminal pane of
/// its own, in the file's directory, which takes focus.
#[gpui::test]
fn a_terminal_application_opens_in_a_terminal_pane(cx: &mut TestAppContext) {
    use termfiles_protocol::apps::{Choices, DesktopApp};
    let dir = Scratch::new("in-terminal");
    // Read by hand, not by the terminal's loop: it prints nothing, but its end
    // would wake that. See `READ_BY_HAND`.
    termfiles_ui::panels::terminal::READ_BY_HAND.set(true);
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let app = DesktopApp::new(
        "wait.desktop",
        "Wait",
        "sh -c \"sleep 30\" sh %f",
        &["text/plain"],
    )
    .in_terminal();
    let choices = Choices {
        file_type: Some("text/plain".into()),
        for_type: vec![app],
        has_default: false,
        others: Vec::new(),
    };
    let from = pane_on(&workspace, &dir.path("a"), cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.offer_apps(dir.path("a/note"), from, choices, window, cx);
        });
    });
    let titles = cx.update(|_, cx| workspace.read(cx).palette().unwrap().titles(cx));
    assert_eq!(titles, ["Wait (terminal)"]);
    cx.update(|window, cx| workspace.update(cx, |w, cx| w.run_palette(0, window, cx)));
    cx.run_until_parked();

    let terminal = terminals(&workspace, cx).into_iter().next();
    let terminal = cx.update(|window, cx| {
        terminal.map(|terminal| {
            let terminal = terminal.read(cx);
            (
                terminal.focus.is_focused(window),
                terminal.pane.read(cx).cwd(),
                terminal.pane.read(cx).is_running(),
            )
        })
    });
    let (focused, cwd, running) = terminal.expect("a terminal pane");
    assert!(focused, "it takes focus");
    assert_eq!(cwd, Some(dir.path("a")));
    assert!(running);
    assert_eq!(notice(&workspace, cx), None);

    // One that is not there is reported, and no pane opens for it.
    let missing = DesktopApp::new("x.desktop", "X", "termfiles-no-such-app %f", &[]).in_terminal();
    let choices = Choices {
        file_type: None,
        for_type: vec![missing],
        has_default: false,
        others: Vec::new(),
    };
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.offer_apps(dir.path("a/note"), from, choices, window, cx);
            workspace.run_palette(0, window, cx);
        });
    });
    cx.run_until_parked();
    let said = notice(&workspace, cx).expect("a notice");
    assert!(
        said.starts_with("cannot run termfiles-no-such-app"),
        "{said}"
    );
    let terminals = cx.update(|_, cx| {
        workspace
            .read(cx)
            .all_panels(cx)
            .into_iter()
            .filter(|pane| matches!(pane, termfiles_ui::panels::panel::Panel::Terminal(_)))
            .count()
    });
    assert_eq!(terminals, 1);
}

/// Give focus to the file pane on `dir`.
pub fn focus_pane(workspace: &Entity<Workspace>, dir: &Path, cx: &mut VisualTestContext) {
    let files = files_on(workspace, dir, cx);
    cx.update(|window, cx| {
        let focus = files.read(cx).focus.clone();
        focus.focus(window, cx);
    });
    cx.run_until_parked();
}

/// The name under the cursor of the file pane on `dir`.
fn cursor_in(
    workspace: &Entity<Workspace>,
    dir: &Path,
    cx: &mut VisualTestContext,
) -> Option<String> {
    let files = files_on(workspace, dir, cx);
    cx.update(|_window, cx| {
        let pane = files.read(cx).pane.read(cx).state();
        pane.cursor_entry().map(|entry| entry.name.clone())
    })
}

/// Ctrl+C in one pane and Ctrl+V in another copies; Ctrl+X moves, and
/// only the once.
#[gpui::test]
fn copy_and_cut_paste_into_another_pane(cx: &mut TestAppContext) {
    let dir = Scratch::new("clipboard");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());

    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("ctrl-c");
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied, Some(dir.path("a/note").display().to_string()));
    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    assert_eq!(fs::read_to_string(dir.path("b/note")).unwrap(), "hi");
    assert!(dir.path("a/note").exists(), "a copy leaves the original");

    // Pasting the same again finds the name taken, and asks.
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    let asked = super::name_taken::asking(&workspace, cx).expect("asked");
    super::name_taken::cancel(&asked, cx);
    assert_eq!(fs::read_to_string(dir.path("b/note")).unwrap(), "hi");

    fs::remove_file(dir.path("b/note")).unwrap();
    focus_pane(&workspace, &dir.path("a"), cx);
    cx.simulate_keystrokes("ctrl-x");
    focus_pane(&workspace, &dir.path("b"), cx);
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    assert!(dir.path("b/note").exists());
    assert!(!dir.path("a/note").exists(), "a cut moves it");
    assert_eq!(listed(&workspace, &dir.path("b"), cx), ["sub", "note"]);
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    assert_eq!(notice(&workspace, cx).as_deref(), Some("nothing to paste"));
}

/// F2 puts the name in a field in its row, to type a new one in; Ctrl+N
/// asks a name in the palette, making a file, or a folder for a name
/// ending in `/`; the cursor goes to what was made.
#[gpui::test]
fn rename_in_the_row_and_create_go_to_what_they_make(cx: &mut TestAppContext) {
    let dir = Scratch::new("names");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    cx.update(|window, _| window.activate_window());
    focus_pane(&workspace, &dir.path("a"), cx);

    cx.simulate_keystrokes("f2");
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert!(
        cx.debug_bounds("rename-field").is_some(),
        "a field in the row"
    );
    assert!(
        cx.update(|_, cx| workspace.read(cx).palette().is_none()),
        "not the palette"
    );
    cx.simulate_keystrokes("ctrl-a");
    cx.simulate_input("renamed.txt");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(dir.path("a/renamed.txt").exists());
    assert!(!dir.path("a/note").exists());
    assert_eq!(
        cursor_in(&workspace, &dir.path("a"), cx).as_deref(),
        Some("renamed.txt")
    );

    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("made/");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(dir.path("a/made").is_dir());
    assert_eq!(
        cursor_in(&workspace, &dir.path("a"), cx).as_deref(),
        Some("made")
    );
}

/// Shift+Delete asks first; only confirming deletes.
#[gpui::test]
fn delete_permanently_asks_first(cx: &mut TestAppContext) {
    let dir = Scratch::new("delete");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    focus_pane(&workspace, &dir.path("a"), cx);

    cx.simulate_keystrokes("shift-delete");
    let titles = cx.update(|_, cx| workspace.read(cx).palette().unwrap().titles(cx));
    assert_eq!(titles[1], "Cancel");
    assert!(
        titles[0].starts_with("Delete note permanently"),
        "{titles:?}"
    );
    cx.update(|window, cx| workspace.update(cx, |w, cx| w.run_palette(1, window, cx)));
    cx.run_until_parked();
    assert!(dir.path("a/note").exists(), "cancelled");

    cx.simulate_keystrokes("shift-delete");
    cx.update(|window, cx| workspace.update(cx, |w, cx| w.run_palette(0, window, cx)));
    cx.run_until_parked();
    assert!(!dir.path("a/note").exists());
    assert_eq!(listed(&workspace, &dir.path("a"), cx), Vec::<String>::new());
}

#[gpui::test]
fn a_drop_that_would_write_over_a_file_is_refused(cx: &mut TestAppContext) {
    let dir = Scratch::new("taken");
    fs::write(dir.path("b/note"), "old").unwrap();
    let (workspace, cx) =
        super::name_taken::with_taken(cx, &dir, termfiles_ui::settings::WhenTaken::Refuse, None);

    drag(
        format!("file-row {}", dir.path("a/note").display()),
        format!("files-header {}", dir.path("b").display()),
        Modifiers::none(),
        cx,
    );

    assert!(dir.path("a/note").exists());
    assert_eq!(fs::read_to_string(dir.path("b/note")).unwrap(), "old");
    assert!(
        notice(&workspace, cx).is_some_and(|text| text.contains("already has note")),
        "{:?}",
        notice(&workspace, cx)
    );
}

/// `termfiles <path>`: a pane with a `default-dir`, or with no directory,
/// starts in the folder asked for, a file pane there with its cursor on the
/// file asked for and focus; a pane with a `dir` stays there.
#[gpui::test]
fn a_start_path_starts_every_pane_but_one_with_a_dir(cx: &mut TestAppContext) {
    let dir = Scratch::new("start-at");
    let text = format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ files = {{ dir = "{b}" }} }}] }},
          {{ tabs = [{{ files = {{ default-dir = "{b}" }} }}] }},
          {{ tabs = [{{ terminal = {{ shell = "@cat@" }} }}] }},
        ]
        "#,
        b = dir.path("b").display()
    );
    let mut layout = termfiles_protocol::layout::Layout::parse(
        &with_programs(&text),
        termfiles_ui::is_icon,
        home(),
    )
    .expect("a layout");
    let start = termfiles::app::Start {
        path: dir.path("a/note"),
        reveal: false,
    };
    let folder = start.folder();
    assert_eq!(folder, dir.path("a"), "a file starts in its folder");
    layout.root.start_in(&folder);
    let (workspace, _, cx) = workspace_of(cx, layout);
    cx.update(|window, _| window.activate_window());
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.start_at(&start.path, &folder, start.reveal, window, cx)
        })
    });
    cx.run_until_parked();

    let panes = file_panels(&workspace, cx);
    let cwds: Vec<PathBuf> = panes.iter().map(|files| cwd_of(files, cx)).collect();
    assert_eq!(
        cwds,
        [dir.path("b"), dir.path("a")],
        "`dir` kept, `default-dir` not"
    );
    assert_eq!(
        cursor_in(&workspace, &dir.path("a"), cx).as_deref(),
        Some("note")
    );
    let focused = cx.update(|window, cx| panes[1].read(cx).focus.contains_focused(window, cx));
    assert!(focused, "the pane there takes focus");
    let terminal = terminals(&workspace, cx).remove(0);
    let started = cx.update(|_, cx| terminal.read(cx).start_dir.clone());
    assert_eq!(
        started,
        Some(dir.path("a")),
        "a terminal with no directory too"
    );
}

/// The name field starts with the name before its extension selected, so
/// what is typed keeps the extension; Escape leaves the name as it was;
/// focus leaving the field (to another pane) sets the name typed.
#[gpui::test]
fn the_name_field_keeps_the_extension_and_ends_by_escape_or_leaving(cx: &mut TestAppContext) {
    let dir = Scratch::new("rename-field");
    fs::write(dir.path("a/report.txt"), "").unwrap();
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    cx.update(|window, _| window.activate_window());
    let files = files_on(&workspace, &dir.path("a"), cx);
    let start_on = |name: &str, cx: &mut VisualTestContext| {
        cx.update(|_, cx| files.update(cx, |files, cx| files.reload(cx)));
        cx.run_until_parked();
        focus_pane(&workspace, &dir.path("a"), cx);
        cx.update(|_, cx| {
            let pane = files.read(cx).pane.clone();
            pane.update(cx, |pane, cx| {
                pane.send(
                    termfiles_files_protocol::Command::PutCursorOn(name.to_string()),
                    cx,
                )
            });
        });
        cx.simulate_keystrokes("f2");
        cx.run_until_parked();
    };

    start_on("report.txt", cx);
    cx.simulate_input("summary");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(dir.path("a/summary.txt").exists(), "the extension kept");

    start_on("summary.txt", cx);
    cx.simulate_input("other");
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| files.read(cx).is_renaming()));
    assert!(dir.path("a/summary.txt").exists(), "left as it was");
    assert!(!dir.path("a/other.txt").exists());

    // Backspace with nothing before the caret is passed on by the field;
    // the listing's Backspace (the parent folder) does not take it.
    start_on("summary.txt", cx);
    cx.simulate_keystrokes("backspace backspace backspace");
    cx.run_until_parked();
    assert_eq!(cwd_of(&files, cx), dir.path("a"), "still in the folder");
    assert!(cx.update(|_, cx| files.read(cx).is_renaming()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    start_on("summary.txt", cx);
    cx.simulate_input("final");
    focus_pane(&workspace, &dir.path("b"), cx);
    cx.run_until_parked();
    assert!(dir.path("a/final.txt").exists(), "set as focus left");
}

#[test]
fn pasted_text_gives_the_paths_that_are_there() {
    let dir = TempDir::new("paste");
    fs::create_dir_all(dir.join("日記 帳")).unwrap();
    let text = format!(
        "{}\nfile://{}/%E6%97%A5%E8%A8%98%20%E5%B8%B3\n  not a path\n/termfiles/no/such/path\n",
        dir.display(),
        dir.display()
    );
    assert_eq!(
        termfiles_ui::panels::file_ops::clipboard::pasted_paths(&text),
        [dir.to_path_buf(), dir.join("日記 帳")]
    );
}
