//! The command palette, driven by its keys: what it offers where, and
//! that a command runs on the pane it was asked for from.

use super::*;
use gpui_kit::component::dock::PaneRef;
use std::path::Path;
use termfiles_protocol::layout::{self, Layout};

/// A workspace of a file pane beside a terminal showing `text`, and
/// the two panes.
///
/// The terminal runs `cat`, which prints nothing unless given input: a
/// shell's prompt would arrive from the pty's reader thread at any
/// moment, which the test scheduler refuses as nondeterminism.
pub fn workspace_with_text<'a>(
    cx: &'a mut TestAppContext,
    text: &'static [u8],
) -> (
    Entity<Workspace>,
    Entity<FilesPanel>,
    Entity<TerminalPanel>,
    &'a mut VisualTestContext,
) {
    init_kit(cx);
    let layout = Layout::parse(
        &with_programs(
            r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ terminal = { dir = "/", shell = "@cat@" } }] },
        ]
        "#,
        ),
        termfiles_ui::is_icon,
        home(),
    )
    .unwrap();
    let (workspace, cx) =
        cx.add_window_view(move |window, cx| Workspace::new(&layout.root, &[], window, cx));
    cx.run_until_parked();
    let (files, terminal) = cx.update(|_window, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        let tree = dock.layout(DockPlacement::Center).expect("a center tree");
        let (mut files, mut terminal) = (None, None);
        tree.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, .. } = node.kind() {
                for panel in panels {
                    let view = dock.panel(*panel).expect("a docked panel").view();
                    if let Ok(found) = view.clone().downcast::<FilesPanel>() {
                        files = Some(found);
                    } else if let Ok(found) = view.downcast::<TerminalPanel>() {
                        terminal = Some(found);
                    }
                }
            }
        });
        (files.expect("a file pane"), terminal.expect("a terminal"))
    });
    cx.update(|_window, cx| {
        terminal.update(cx, |terminal, cx| {
            terminal.pane.update(cx, |pane, cx| {
                pane.send(
                    termfiles_terminal_protocol::Command::Feed(text.to_vec()),
                    cx,
                )
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    (workspace, files, terminal, cx)
}

fn offered(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<Vec<String>> {
    cx.update(|_window, cx| {
        workspace
            .read(cx)
            .palette()
            .map(|palette| palette.titles(cx))
    })
}

/// From a terminal, the palette offers the terminal's commands and
/// the window's, and not a file pane's.
#[gpui::test]
fn the_palette_offers_what_works_where_focus_is(cx: &mut TestAppContext) {
    let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
    cx.simulate_keystrokes("ctrl-shift-p");
    let titles = offered(&workspace, cx).expect("the palette opened");
    assert!(
        titles.iter().any(|title| title == "Terminal: Copy"),
        "{titles:?}"
    );
    assert!(
        titles
            .iter()
            .any(|title| title == "Workspace: New Terminal"),
        "{titles:?}"
    );
    assert!(
        !titles.iter().any(|title| title.starts_with("Files:")),
        "a file pane's commands mean nothing in a terminal: {titles:?}"
    );
    assert!(
        !titles.iter().any(|title| title.contains("Command Palette")),
        "the palette does not list itself: {titles:?}"
    );
}

/// From a file pane, it is the file pane's commands instead.
#[gpui::test]
fn from_a_file_pane_it_offers_the_file_panes_commands(cx: &mut TestAppContext) {
    let (workspace, files, _terminal, cx) = workspace_with_text(cx, b"");
    cx.update(|window, cx| files.read(cx).focus.clone().focus(window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-shift-p");
    let titles = offered(&workspace, cx).expect("the palette opened");
    assert!(
        titles.iter().any(|title| title == "Files: Open"),
        "{titles:?}"
    );
    assert!(
        !titles.iter().any(|title| title.starts_with("Terminal:")),
        "{titles:?}"
    );
}

/// A command chosen by typing and Enter runs on the terminal the
/// palette was opened from — not on the palette, which is where
/// focus was when Enter was pressed.
#[gpui::test]
fn a_chosen_command_runs_on_the_pane_it_was_asked_from(cx: &mut TestAppContext) {
    let (workspace, _files, terminal, cx) = workspace_with_text(cx, b"hello");
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.simulate_input("Select All");
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    assert_eq!(
        offered(&workspace, cx),
        None,
        "running a command closes the palette"
    );
    // Everything is selected, the text fed in among it.
    let selected = cx.update(|_window, cx| terminal.read(cx).pane.read(cx).selected_text());
    assert!(
        selected
            .as_deref()
            .is_some_and(|text| text.contains("hello")),
        "Select All ran on the terminal: {selected:?}"
    );
    assert!(
        cx.update(|window, cx| terminal.read(cx).focus.is_focused(window)),
        "and focus is back on the terminal"
    );
}

/// Escape closes it and gives focus back.
#[gpui::test]
fn escape_closes_the_palette(cx: &mut TestAppContext) {
    let (workspace, _files, terminal, cx) = workspace_with_text(cx, b"");
    cx.simulate_keystrokes("ctrl-shift-p");
    assert!(offered(&workspace, cx).is_some());
    assert!(!cx.update(|window, cx| terminal.read(cx).focus.is_focused(window)));

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(offered(&workspace, cx), None);
    assert!(cx.update(|window, cx| terminal.read(cx).focus.is_focused(window)));
}

// ---- saving the layout ----

fn scratch_dir(name: &str) -> TempDir {
    TempDir::new(&format!("save-test-{name}"))
}

/// Point the workspace's saving at `dir`, as though it started from
/// `source`.
fn save_into(
    workspace: &Entity<Workspace>,
    source: layout::Source,
    dir: &Path,
    cx: &mut VisualTestContext,
) {
    let dir = dir.to_owned();
    cx.update(|_window, cx| {
        workspace.update(cx, |workspace, _| {
            workspace.saving.source = Some(source);
            workspace.saving.layouts_dir = Some(dir);
        })
    });
}

fn run_command(title: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.simulate_input(title);
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

fn notice(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_window, cx| {
        workspace
            .read(cx)
            .notice
            .as_ref()
            .map(|notice| notice.text.to_string())
    })
}

/// "Save Layout As" asks for a name in the palette, and saves what is
/// on screen under it: the split, its share, each pane and where it is.
#[gpui::test]
fn save_layout_as_writes_what_is_on_screen(cx: &mut TestAppContext) {
    let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
    let dir = scratch_dir("save-as");
    let source = layout::Source {
        path: None,
        text: "version = 1\napp-id = \"kept\"\n[root]\ntabs = [{ files = {} }]\n".into(),
    };
    save_into(&workspace, source, &dir, cx);

    run_command("Save Layout As", cx);
    assert!(
        offered(&workspace, cx).is_some_and(|rows| rows.is_empty()),
        "the palette now asks for a name, and nothing is typed yet"
    );
    cx.simulate_input("mine");
    cx.run_until_parked();
    assert_eq!(
        offered(&workspace, cx),
        Some(vec!["Save as “mine”".to_string()])
    );
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();

    assert_eq!(offered(&workspace, cx), None, "saving closes the palette");
    let text = std::fs::read_to_string(dir.join("mine.toml")).expect("the layout was saved");
    let saved = Layout::parse(&text, termfiles_ui::is_icon, home()).unwrap();
    assert_eq!(
        saved.app_id, "kept",
        "the rest of the layout it started from is kept"
    );
    let layout::Node::Split { axis, children } = saved.root else {
        panic!("a split, as on screen:\n{text}");
    };
    assert_eq!(axis, layout::Axis::Horizontal);
    assert!(
        matches!(children[0].0, Some(layout::Length::Percent(_))),
        "the first pane's share is saved:\n{text}"
    );
    assert_eq!(children[1].0, None, "the last takes the rest");
    assert_eq!(
        children[0].1,
        layout::Node::Tabs(layout::Group::of(vec![layout::Tab::files("/")]))
    );
    assert_eq!(
        children[1].1,
        layout::Node::Tabs(layout::Group::of(vec![layout::Tab::terminal(
            "/",
            Some(crate::test_programs::CAT)
        )]))
    );
    assert!(
        notice(&workspace, cx).is_some_and(|text| text.starts_with("Saved")),
        "the save reports it"
    );
}

/// An existing layout is offered to replace, and the name typed
/// exactly comes first.
#[gpui::test]
fn save_layout_as_offers_the_layouts_there_are(cx: &mut TestAppContext) {
    let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
    let dir = scratch_dir("offers");
    for name in ["terminal", "files", "term"] {
        std::fs::write(dir.join(format!("{name}.toml")), "").unwrap();
    }
    let source = layout::Source {
        path: None,
        text: layout::BUILTIN.into(),
    };
    save_into(&workspace, source, &dir, cx);

    run_command("Save Layout As", cx);
    cx.simulate_input("term");
    cx.run_until_parked();
    assert_eq!(
        offered(&workspace, cx),
        Some(vec![
            "Replace “term”".to_string(),
            "Replace “terminal”".to_string()
        ])
    );
}

/// "Save Layout" writes over the file the window started from, and
/// keeps the rest of that file. (That a terminal is saved where its
/// shell has `cd`-ed to is the pty's `cwd`, tested in the terminal
/// crate: the shell here is a silent `cat`, which cannot move.)
#[gpui::test]
fn save_layout_writes_over_the_file_it_started_from(cx: &mut TestAppContext) {
    let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
    let dir = scratch_dir("save");
    let path = dir.join("mine.toml");
    let text = "# mine\nversion = 1\n[root]\ntabs = [{ files = {} }]\n";
    std::fs::write(&path, text).unwrap();
    let source = layout::Source {
        path: Some(path.clone()),
        text: text.into(),
    };
    save_into(&workspace, source, &dir, cx);

    run_command("Save Layout", cx);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.starts_with("# mine\n"),
        "the file's own text is kept:\n{text}"
    );
    let saved = Layout::parse(&text, termfiles_ui::is_icon, home()).unwrap();
    let layout::Node::Split { children, .. } = saved.root else {
        panic!("a split:\n{text}");
    };
    assert_eq!(
        children[1].1,
        layout::Node::Tabs(layout::Group::of(vec![layout::Tab::terminal(
            "/",
            Some(crate::test_programs::CAT)
        )])),
        "the terminal is saved where it is"
    );
}

// ---- termfiles msg ----

fn message(
    workspace: &Entity<Workspace>,
    words: &[&str],
    cx: &mut VisualTestContext,
) -> Result<String, String> {
    let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    // As the app answers one: the reply once what it dispatched has run.
    let reply = cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.handle_message(&words, window, cx)
        })
    });
    let reply =
        cx.update(|_, cx| workspace.update(cx, |workspace, _| workspace.message_ran(reply)));
    cx.run_until_parked();
    reply
}

fn files_count(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_window, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        let mut count = 0;
        dock.layout(DockPlacement::Center)
            .expect("a center tree")
            .root()
            .walk(&mut |node| {
                if let PaneRef::Tabs { panels, .. } = node.kind() {
                    count += panels
                        .iter()
                        .filter(|panel| {
                            dock.panel(**panel)
                                .is_some_and(|view| view.view().downcast::<FilesPanel>().is_ok())
                        })
                        .count();
                }
            });
        count
    })
}

/// `action` runs an action as its key would, from where focus is.
#[gpui::test]
fn a_message_runs_an_action(cx: &mut TestAppContext) {
    let (workspace, _files, terminal, cx) = workspace_with_text(cx, b"hello");
    assert_eq!(files_count(&workspace, cx), 1);
    assert_eq!(
        message(&workspace, &["action", "workspace::NewFiles"], cx),
        Ok(String::new())
    );
    assert_eq!(files_count(&workspace, cx), 2, "a file pane was opened");

    // Back on the first terminal, a terminal's action acts on it.
    cx.update(|window, cx| terminal.read(cx).focus.clone().focus(window, cx));
    cx.run_until_parked();
    assert_eq!(
        message(&workspace, &["action", "terminal::SelectAll"], cx),
        Ok(String::new())
    );
    assert!(
        cx.update(|_window, cx| terminal.read(cx).pane.read(cx).has_selection()),
        "Select All ran on the focused terminal"
    );
}

#[gpui::test]
fn a_message_that_cannot_run_is_refused(cx: &mut TestAppContext) {
    let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
    let error = |words: &[&str], cx: &mut VisualTestContext| {
        message(&workspace, words, cx).expect_err("refused")
    };
    assert!(error(&["action", "workspace::Nope"], cx).contains("no action"));
    assert!(
        error(&["action", "files::Open"], cx).contains("nothing where focus is"),
        "a file pane's action, while a terminal has focus"
    );
    assert!(
        error(&["action", "workspace::NewTerminalIn"], cx).contains("needs `args"),
        "an action that needs a group named cannot be sent"
    );
    assert!(
        error(&["action", "workspace::SaveLayout", "{ pane = \"x\" }"], cx)
            .contains("takes no args"),
        "args for an action that takes none"
    );
    assert!(
        error(&["action", "workspace::ClosePanel", "pane = x"], cx).contains("bad args"),
        "a name not quoted"
    );
    assert!(error(&["dance"], cx).contains("unknown message"));
}

/// `save-layout` saves, and says where.
#[gpui::test]
fn a_message_saves_the_layout(cx: &mut TestAppContext) {
    let (workspace, _files, _terminal, cx) = workspace_with_text(cx, b"");
    let dir = scratch_dir("msg-save");
    let source = layout::Source {
        path: None,
        text: layout::BUILTIN.into(),
    };
    save_into(&workspace, source, &dir, cx);
    let reply = message(&workspace, &["save-layout", "from-msg"], cx).unwrap();
    assert!(reply.contains("from-msg.toml"), "{reply}");
    assert!(dir.join("from-msg.toml").is_file());
    assert!(message(&workspace, &["save-layout", "../out"], cx).is_err());
}

/// A message's args name what the action acts on, as a keymap row's do:
/// a pane of no such name is said in the reply, and a notice; with none,
/// the action acts on the focused pane.
#[gpui::test]
fn a_message_names_what_its_action_acts_on(cx: &mut TestAppContext) {
    let (workspace, files, terminal, cx) = workspace_with_text(cx, b"");
    cx.update(|window, cx| files.read(cx).focus.clone().focus(window, cx));
    cx.run_until_parked();

    let reply = message(
        &workspace,
        &["action", "workspace::ClosePanel", "pane = \"nobody\""],
        cx,
    );
    assert!(
        reply
            .as_ref()
            .is_err_and(|err| err.contains("no pane is named")),
        "{reply:?}"
    );
    let said = super::file_drops::notice(&workspace, cx).unwrap_or_default();
    assert!(said.contains("no pane is named"), "{said}");

    // With no args, the focused pane.
    let terminal_id = terminal.entity_id();
    cx.update(|window, cx| terminal.read(cx).focus.clone().focus(window, cx));
    cx.run_until_parked();
    assert_eq!(
        message(&workspace, &["action", "workspace::FloatPanel"], cx),
        Ok(String::new())
    );
    let floats = cx.update(|_, cx| workspace.read(cx).floating_index(terminal_id).is_some());
    assert!(floats, "the focused terminal floats");
}
