//! Panes sending their moves one way: who follows whom, the last focused
//! choosing where a move goes, and keeping it in a layout.

use super::*;
use crate::actions::workspace::{SendMovesTo, SplitPane};
use crate::layout;
use termfiles_files::{Columns, Sort, SortKey, ViewOptions};

/// Two file panes in different directories, each sending to a terminal,
/// which sends to the one of them focused last.
const TWO_TO_ONE: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { tabs = [{ files = { dir = "/", name = "a", sends-to = ["t"] } }] },
      { tabs = [{ files = { dir = "/tmp", name = "b", sends-to = ["t"] } }] },
      { tabs = [{ terminal = { dir = "/usr", shell = "@cat@", name = "t", sends-to = ["a", "b"], send = "last-focused" } }] },
    ]
"#;

struct Panes {
    a: Entity<FilesPanel>,
    b: Entity<FilesPanel>,
    t: Entity<TerminalPanel>,
}

fn panes(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Panes {
    let ids = group_panels(workspace, cx);
    cx.update(|_window, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        let view = |ix: usize| dock.panel(PanelId::from(ids[ix])).expect("docked").view();
        Panes {
            a: view(0).downcast().expect("a file pane"),
            b: view(1).downcast().expect("a file pane"),
            t: view(2).downcast().expect("a terminal"),
        }
    })
}

/// Give `focus` focus, in a window that is active: only then does
/// gpui report the focus moving in.
fn focus(focus: FocusHandle, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.activate_window();
        focus.focus(window, cx);
        window.refresh();
    });
    cx.run_until_parked();
}

fn say(workspace: &Entity<Workspace>, words: &[&str], cx: &mut VisualTestContext) -> String {
    let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    let reply = cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.handle_message(&words, window, cx)
        })
    });
    cx.run_until_parked();
    reply.expect("a reply")
}

/// The terminal is asked to go where the file pane focused last is, and
/// its own move reaches only that file pane.
#[gpui::test]
fn the_last_focused_file_pane_and_the_terminal_follow_each_other(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
    let Panes { a, b, t } = panes(&workspace, cx);
    let id = t.entity_id().as_u64().to_string();
    say(&workspace, &["shell-ready", &id], cx);

    focus(cx.update(|_window, cx| b.read(cx).focus.clone()), cx);
    assert_eq!(
        say(&workspace, &["take-cd", &id], cx),
        "/tmp",
        "focusing b sends it"
    );
    focus(cx.update(|_window, cx| a.read(cx).focus.clone()), cx);
    assert_eq!(say(&workspace, &["take-cd", &id], cx), "/", "then a");

    cx.update(|_window, cx| t.update(cx, |_, cx| cx.emit(TerminalMoved("/var".into()))));
    cx.run_until_parked();
    assert_eq!(cwd_of(&a, cx), PathBuf::from("/var"), "a was focused last");
    assert_eq!(cwd_of(&b, cx), PathBuf::from("/tmp"), "b stays");
}

/// One way: a file pane's move reaches the terminal, and not the other
/// file pane, which a does not send to.
#[gpui::test]
fn a_move_goes_only_where_it_is_sent(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
    let Panes { a, b, t } = panes(&workspace, cx);
    let id = t.entity_id().as_u64().to_string();
    say(&workspace, &["shell-ready", &id], cx);

    cx.update(|_window, cx| a.update(cx, |a, cx| a.navigate_to("/etc".into(), cx)));
    cx.run_until_parked();
    assert_eq!(say(&workspace, &["take-cd", &id], cx), "/etc");
    assert_eq!(cwd_of(&b, cx), PathBuf::from("/tmp"));
}

/// Send Moves To… lists how moves go first, then the other panes, each
/// marked when sent to; choosing a row toggles it.
#[gpui::test]
fn send_moves_to_toggles_its_rows(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
    let Panes { a, t, .. } = panes(&workspace, cx);
    let titles = |cx: &mut VisualTestContext| {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .palette
                .as_ref()
                .map(|palette| palette.titles(cx))
                .expect("the palette is open")
        })
    };
    let choose = |row: usize, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run_palette(row, window, cx))
        });
    };

    cx.dispatch_action(SendMovesTo(t.entity_id().into()));
    cx.run_until_parked();
    let rows = titles(cx);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows[0].starts_with("✓ Only to the one"), "{rows:?}");
    assert!(rows[1].starts_with("✓ File pane in /"), "{rows:?}");
    assert!(rows[2].starts_with("✓ File pane in /tmp"), "{rows:?}");

    choose(0, cx);
    let (only, to_a) = cx.update(|_window, cx| {
        let sends = &workspace.read(cx).sends;
        (
            sends.is_last_focused_only(t.entity_id()),
            sends.sends_to(t.entity_id(), a.entity_id()),
        )
    });
    assert!(!only, "now to all of them");
    assert!(to_a);

    cx.dispatch_action(SendMovesTo(t.entity_id().into()));
    cx.run_until_parked();
    choose(1, cx);
    let to_a = cx.update(|_window, cx| {
        workspace
            .read(cx)
            .sends
            .sends_to(t.entity_id(), a.entity_id())
    });
    assert!(!to_a, "a chosen again: no longer sent to");
}

/// A save writes the sends back, naming the panes sent to, and reads
/// back as what it was.
#[gpui::test]
fn a_save_keeps_the_sends(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
    let root = cx
        .update(|_window, cx| workspace.read(cx).layout_root(cx))
        .expect("a root");
    let layout::Node::Split { children, .. } = &root else {
        panic!("a split");
    };
    let tabs: Vec<_> = children
        .iter()
        .map(|(_, node)| match node {
            layout::Node::Tabs(layout::Group { tabs, .. }) => tabs[0].clone(),
            layout::Node::Split { .. } => panic!("groups"),
        })
        .collect();
    let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    assert_eq!(tabs[0].name.as_deref(), Some("a"), "the layout's name");
    assert_eq!(tabs[0].sends_to, names(&["t"]));
    assert_eq!(tabs[1].sends_to, names(&["t"]));
    assert_eq!(tabs[2].sends_to, names(&["a", "b"]));
    assert_eq!(tabs[2].send, layout::Send::LastFocused);
    assert_eq!(tabs[0].send, layout::Send::All);

    let text = layout::replace_root(layout::BUILTIN, &root).unwrap();
    assert_eq!(layout::Layout::parse(&text).unwrap().root, root, "{text}");
}

/// A terminal sending to one file pane, or to two at once, and the first
/// file pane sending to the terminal.
fn sending(to: &str, send: &str) -> String {
    format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ files = {{ dir = "/tmp", name = "a", sends-to = ["t"] }} }}] }},
          {{ tabs = [{{ files = {{ dir = "/", name = "b" }} }}] }},
          {{ tabs = [{{ terminal = {{ shell = "@cat@", name = "t", sends-to = {to}, send = "{send}" }} }}] }},
        ]
        "#
    )
}

/// Splitting a file pane the terminal sends to opens another beside it,
/// in its directory, and the terminal then sends to the one of the two
/// focused last, while the new pane sends to the terminal as the first
/// does.
#[gpui::test]
fn a_split_pane_joins_what_is_sent_to_the_pane(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &sending(r#"["a"]"#, "all"));
    let Panes { a, b, t } = panes(&workspace, cx);
    cx.dispatch_action(SplitPane(a.entity_id().into()));
    cx.run_until_parked();

    let ids = group_panels(&workspace, cx);
    assert_eq!(ids.len(), 4, "a pane more");
    assert_eq!(ids[0], a.entity_id());
    let new = ids[1];
    assert_eq!(ids[2..], [b.entity_id(), t.entity_id()], "beside a");
    let (dir, targets, only, new_targets) = cx.update(|_window, cx| {
        let workspace = workspace.read(cx);
        let dock = workspace.dock.read(cx);
        let files: Entity<FilesPanel> = dock
            .panel(PanelId::from(new))
            .expect("docked")
            .view()
            .downcast()
            .expect("a file pane, like a");
        (
            files.read(cx).cwd(cx),
            workspace.sends.targets(t.entity_id()).collect::<Vec<_>>(),
            workspace.sends.is_last_focused_only(t.entity_id()),
            workspace.sends.targets(new).collect::<Vec<_>>(),
        )
    });
    assert_eq!(dir, PathBuf::from("/tmp"), "where a is");
    assert_eq!(targets, [a.entity_id(), new]);
    assert!(only, "to the one focused last");
    assert_eq!(new_targets, [t.entity_id()], "and it sends where a does");
}

/// A file pane split off another shows its rows as that one does (hidden
/// names, order, columns), not as `[files]` starts a pane; after that,
/// each pane's are its own.
#[gpui::test]
fn a_split_file_pane_shows_its_rows_as_the_pane_split(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &sending(r#"["a"]"#, "all"));
    let Panes { a, .. } = panes(&workspace, cx);
    let shown = ViewOptions {
        show_hidden: true,
        sort: Sort {
            key: SortKey::Modified,
            reverse: true,
        },
        columns: Columns {
            size: false,
            modified: true,
        },
    };
    a.update(cx, |a, cx| a.set_view_options(shown, cx));
    cx.dispatch_action(SplitPane(a.entity_id().into()));
    cx.run_until_parked();

    let new = group_panels(&workspace, cx)[1];
    let new: Entity<FilesPanel> = cx.update(|_window, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        let view = dock.panel(PanelId::from(new)).expect("docked").view();
        view.downcast().expect("a file pane, like a")
    });
    assert_eq!(cx.update(|_, cx| new.read(cx).view_options(cx)), shown);

    new.update(cx, |new, cx| {
        new.set_view_options(ViewOptions::default(), cx)
    });
    assert_eq!(
        cx.update(|_, cx| a.read(cx).view_options(cx)),
        shown,
        "a keeps its own"
    );
}

/// A terminal that sends to two panes at once wants both to follow, so
/// a pane it sends to cannot be split; one sending to the last focused
/// already can.
#[gpui::test]
fn a_pane_sent_to_with_others_at_once_cannot_split(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &sending(r#"["a", "b"]"#, "all"));
    let Panes { a, .. } = panes(&workspace, cx);
    assert!(!cx.update(|_window, cx| workspace.read(cx).can_split(a.entity_id())));
    cx.dispatch_action(SplitPane(a.entity_id().into()));
    cx.run_until_parked();
    assert_eq!(group_panels(&workspace, cx).len(), 3, "nothing opened");

    let (workspace, _, cx) = workspace_from(cx, &sending(r#"["a", "b"]"#, "last-focused"));
    let Panes { a, .. } = panes(&workspace, cx);
    assert!(cx.update(|_window, cx| workspace.read(cx).can_split(a.entity_id())));
}

/// A terminal asked to move and still waiting for its shell (a program is
/// running) sends, when it gains focus, where it is going, not
/// where it still is: the pane that moved it is not sent back.
#[gpui::test]
fn a_terminal_waiting_to_move_sends_where_it_is_going(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
    let Panes { a, t, .. } = panes(&workspace, cx);
    let id = t.entity_id().as_u64().to_string();
    say(&workspace, &["shell-ready", &id], cx);
    focus(cx.update(|_window, cx| a.read(cx).focus.clone()), cx);

    cx.update(|_window, cx| a.update(cx, |files, cx| files.navigate_to(PathBuf::from("/var"), cx)));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_window, cx| t.read(cx).pending_cd()),
        Some(PathBuf::from("/var")),
        "waiting: the shell is still in /usr"
    );
    focus(cx.update(|_window, cx| t.read(cx).focus.clone()), cx);
    assert_eq!(
        cwd_of(&a, cx),
        PathBuf::from("/var"),
        "not sent back to /usr"
    );
}

/// A file pane that moves away and back while the terminal's shell runs a
/// program takes back the move it asked for: the terminal waits for
/// nothing, so gaining focus does not send the file pane to where it went
/// in between.
#[gpui::test]
fn moving_back_while_a_program_runs_takes_the_move_back(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
    let Panes { a, t, .. } = panes(&workspace, cx);
    let id = t.entity_id().as_u64().to_string();
    say(&workspace, &["shell-ready", &id], cx);
    focus(cx.update(|_window, cx| a.read(cx).focus.clone()), cx);

    cx.update(|_window, cx| a.update(cx, |files, cx| files.navigate_to(PathBuf::from("/var"), cx)));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_window, cx| t.read(cx).pending_cd()),
        Some(PathBuf::from("/var")),
        "waiting: the shell is still in /usr"
    );
    cx.update(|_window, cx| a.update(cx, |files, cx| files.navigate_to(PathBuf::from("/usr"), cx)));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_window, cx| t.read(cx).pending_cd()),
        None,
        "back where the shell is"
    );
    focus(cx.update(|_window, cx| t.read(cx).focus.clone()), cx);
    assert_eq!(cwd_of(&a, cx), PathBuf::from("/usr"), "not sent to /var");
}

/// A file pane moved before the terminal's shell is up, as at the start,
/// sends its move on all the same: the shell is asked once it is up, and
/// focusing the terminal then does not take the file pane back to where the
/// terminal began.
#[gpui::test]
fn a_move_before_the_shell_is_up_waits_for_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
    let Panes { a, b: _, t } = panes(&workspace, cx);
    let moved = std::env::temp_dir();
    focus(cx.update(|_window, cx| a.read(cx).focus.clone()), cx);
    cx.update(|window, cx| a.update(cx, |a, cx| a.go_to(moved.clone(), window, cx)));
    cx.run_until_parked();
    let id = t.entity_id().as_u64().to_string();
    say(&workspace, &["shell-ready", &id], cx);

    focus(cx.update(|_window, cx| t.read(cx).focus.clone()), cx);
    assert_eq!(cwd_of(&a, cx), moved, "the file pane stays where it went");
    assert_eq!(
        say(&workspace, &["take-cd", &id], cx),
        moved.to_string_lossy(),
        "the shell is asked to go there"
    );
}
