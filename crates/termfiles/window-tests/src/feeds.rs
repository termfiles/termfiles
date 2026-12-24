//! Panes feeding their directory one way: who follows whom, the last
//! focused choosing which pane a feed reaches, and keeping it in a layout.

use super::file_drops::notice;
use super::*;
use termfiles_files_protocol::{Arrangement, Columns, Sort, SortKey, ViewOptions};
use termfiles_protocol::layout;
use termfiles_ui::actions::workspace::{
    FeedCursor, FeedDirectory, SplitPane, SplitPaneInTab, ToggleImmutableGroup,
};
use termfiles_ui::panels::feeds::{Feed, Reach};

/// Two file panes in different directories, each feeding its directory to
/// a terminal, which feeds its own to the one of them focused last.
const TWO_TO_ONE: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { tabs = [{ files = { dir = "/", name = "a", feeds = [{ dir = ["t"] }] } }] },
      { tabs = [{ files = { dir = "/tmp", name = "b", feeds = [{ dir = ["t"] }] } }] },
      { tabs = [{ terminal = { dir = "/usr", shell = "@cat@", name = "t", feeds = [{ dir = ["a", "b"], only = "last-focused" }] } }] },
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
        "focusing b feeds it"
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

/// Feed ▸ Directory To… lists the panes that can follow, each marked with
/// how it is fed; choosing one asks how it is to be, and the answer sets it.
#[gpui::test]
fn feed_directory_to_asks_which_pane_and_then_how(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, TWO_TO_ONE);
    let Panes { a, t, .. } = panes(&workspace, cx);
    let titles = |cx: &mut VisualTestContext| {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .palette()
                .map(|palette| palette.titles(cx))
                .expect("the palette is open")
        })
    };
    let choose = |row: usize, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run_palette(row, window, cx))
        });
    };

    let reach = |cx: &mut VisualTestContext| {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .feeds
                .reach(t.entity_id(), Feed::Dir, a.entity_id())
        })
    };

    cx.dispatch_action(FeedDirectory(t.entity_id().into()));
    cx.run_until_parked();
    let rows = titles(cx);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[0].starts_with("◐ File pane in /"), "{rows:?}");
    assert!(rows[1].starts_with("◐ File pane in /tmp"), "{rows:?}");

    choose(0, cx);
    cx.run_until_parked();
    let rows = titles(cx);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert!(rows[0].starts_with("   Always"), "{rows:?}");
    assert!(
        rows[1].starts_with("✓ Only when it is the one focused last, of it and File pane in /tmp"),
        "{rows:?}"
    );
    assert!(rows[2].starts_with("   Not at all"), "{rows:?}");
    choose(0, cx);
    assert_eq!(reach(cx), Some(Reach::All), "now always");

    cx.dispatch_action(FeedDirectory(t.entity_id().into()));
    cx.run_until_parked();
    assert!(titles(cx)[0].starts_with("✓ File pane in /"));
    choose(0, cx);
    cx.run_until_parked();
    choose(2, cx);
    assert_eq!(reach(cx), None, "no longer fed");
}

/// A save writes the feeds back, naming the panes fed, and reads back as
/// what it was.
#[gpui::test]
fn a_save_keeps_the_feeds(cx: &mut TestAppContext) {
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
            layout::Node::Tabs(layout::Group { tabs, .. }) => {
                tabs[0].pane().expect("a pane").clone()
            }
            layout::Node::Split { .. } => panic!("groups"),
        })
        .collect();
    let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    assert_eq!(tabs[0].name.as_deref(), Some("a"), "the layout's name");
    let dir_to = |to: &[&str], last_focused| layout::FeedTo {
        what: Feed::Dir,
        to: names(to),
        last_focused,
    };
    assert_eq!(tabs[0].feeds, [dir_to(&["t"], false)]);
    assert_eq!(tabs[1].feeds, [dir_to(&["t"], false)]);
    assert_eq!(tabs[2].feeds, [dir_to(&["a", "b"], true)]);

    let text = layout::replace_root(layout::BUILTIN, &root, termfiles_ui::is_icon, home()).unwrap();
    assert_eq!(
        layout::Layout::parse(&text, termfiles_ui::is_icon, home())
            .unwrap()
            .root,
        root,
        "{text}"
    );
}

/// A terminal feeding its directory to one file pane, or to two at once,
/// `only` (`""` or `, only = "last-focused"`) saying which it reaches, and
/// the first file pane feeding its own to the terminal.
fn feeding(to: &str, only: &str) -> String {
    format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ files = {{ dir = "/tmp", name = "a", feeds = [{{ dir = ["t"] }}] }} }}] }},
          {{ tabs = [{{ files = {{ dir = "/", name = "b" }} }}] }},
          {{ tabs = [{{ terminal = {{ shell = "@cat@", name = "t", feeds = [{{ dir = {to}{only} }}] }} }}] }},
        ]
        "#
    )
}

/// Splitting a file pane the terminal feeds opens another beside it, in
/// its directory, and the terminal then feeds the one of the two focused
/// last, while the new pane feeds the terminal as the first does.
#[gpui::test]
fn a_split_pane_joins_what_feeds_the_pane(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &feeding(r#"["a"]"#, ""));
    let Panes { a, b, t } = panes(&workspace, cx);
    cx.dispatch_action(SplitPane(a.entity_id().into()));
    cx.run_until_parked();

    let ids = group_panels(&workspace, cx);
    assert_eq!(ids.len(), 4, "a pane more");
    assert_eq!(ids[0], a.entity_id());
    let new = ids[1];
    assert_eq!(ids[2..], [b.entity_id(), t.entity_id()], "beside a");
    let (dir, targets, new_targets) = cx.update(|_window, cx| {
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
            workspace
                .feeds
                .of(t.entity_id())
                .next()
                .cloned()
                .expect("t feeds"),
            workspace
                .feeds
                .of(new)
                .next()
                .cloned()
                .expect("the new pane feeds"),
        )
    });
    assert_eq!(dir, PathBuf::from("/tmp"), "where a is");
    assert_eq!(targets.to, [a.entity_id(), new]);
    assert_eq!(targets.reach, Reach::LastFocused, "the one focused last");
    assert_eq!(new_targets.to, [t.entity_id()], "and it feeds what a does");
}

/// Split in New Tab puts the new pane in the same place in the feeds, as the
/// tab after the pane split, and focused, so it is the one fed.
#[gpui::test]
fn a_pane_split_in_a_new_tab_is_next_to_it(cx: &mut TestAppContext) {
    let layout = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ terminal = { shell = "@cat@", name = "t", feeds = [{ dir = ["a"] }] } }] },
          { tabs = [{ files = { dir = "/tmp", name = "a" } }, { log = {} }] },
        ]
    "#;
    let (workspace, _, cx) = workspace_from(cx, layout);
    let all = |cx: &mut VisualTestContext| -> Vec<EntityId> {
        cx.update(|_, cx| {
            let panels = workspace.read(cx).all_panels(cx);
            panels.iter().map(|panel| panel.id()).collect()
        })
    };
    let [t, a, log] = all(cx)[..] else {
        panic!("three panes");
    };
    cx.dispatch_action(SplitPaneInTab(a.into()));
    cx.run_until_parked();

    let after = all(cx);
    let new = after[2];
    assert_eq!(after, [t, a, new, log]);
    let groups = cx.update(|_, cx| tab_groups(workspace.read(cx).dock.read(cx)).len());
    assert_eq!(groups, 2, "no group more");
    let (fed, dir, focused) = cx.update(|window, cx| {
        let workspace = workspace.read(cx);
        let new = workspace.panel(new, cx).expect("a pane");
        let focused = workspace.focused_panel(window, cx).map(|panel| panel.id());
        (workspace.feeds.of(t).next().cloned(), new.dir(cx), focused)
    });
    let fed = fed.expect("t feeds");
    assert_eq!((fed.to, fed.reach), (vec![a, new], Reach::LastFocused));
    assert_eq!(dir, Some("/tmp".into()), "where a is");
    assert_eq!(focused, Some(new));
}

/// There is no tab to open for a pane in an immutable group, or a floating
/// one, which a notice says; Split still works for the first.
#[gpui::test]
fn a_pane_with_no_group_for_a_tab_is_not_split_in_one(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &feeding(r#"["a"]"#, ""));
    let ids = group_panels(&workspace, cx);
    let (a, b) = (ids[0], ids[1]);
    let group = cx.update(|_, cx| workspace.read(cx).group_of(PanelId::from(a), cx));
    cx.dispatch_action(ToggleImmutableGroup(group.expect("a's group").into()));
    cx.dispatch_action(SplitPaneInTab(a.into()));
    cx.run_until_parked();
    assert_eq!(group_panels(&workspace, cx), ids);
    let said = notice(&workspace, cx).expect("a notice");
    assert!(said.contains("immutable"), "{said}");
    cx.dispatch_action(SplitPane(a.into()));
    cx.run_until_parked();
    assert_eq!(group_panels(&workspace, cx).len(), 4);

    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| workspace.float_panel(b, window, cx))
    });
    cx.dispatch_action(SplitPaneInTab(b.into()));
    cx.run_until_parked();
    assert_eq!(group_panels(&workspace, cx).len(), 3);
    let said = notice(&workspace, cx).expect("a notice");
    assert!(said.contains("floats"), "{said}");
}

/// A file pane split off another shows its rows as that one does (hidden
/// names, order, columns), not as `[files]` starts a pane; after that,
/// each pane's are its own.
#[gpui::test]
fn a_split_file_pane_shows_its_rows_as_the_pane_split(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &feeding(r#"["a"]"#, ""));
    let Panes { a, .. } = panes(&workspace, cx);
    let shown = ViewOptions {
        arrangement: Arrangement::Grid,
        show_hidden: true,
        sort: Sort {
            key: SortKey::Modified,
            reverse: true,
        },
        columns: Columns {
            size: false,
            modified: true,
        },
        preview: true,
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

/// A terminal that feeds two panes at once wants both to follow, so a
/// pane it feeds cannot be split; one feeding the last focused already
/// can.
#[gpui::test]
fn a_pane_fed_with_others_at_once_cannot_split(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &feeding(r#"["a", "b"]"#, ""));
    let Panes { a, .. } = panes(&workspace, cx);
    assert!(!cx.update(|_window, cx| workspace.read(cx).can_split(a.entity_id())));
    cx.dispatch_action(SplitPane(a.entity_id().into()));
    cx.run_until_parked();
    assert_eq!(group_panels(&workspace, cx).len(), 3, "nothing opened");

    let (workspace, _, cx) =
        workspace_from(cx, &feeding(r#"["a", "b"]"#, r#", only = "last-focused""#));
    let Panes { a, .. } = panes(&workspace, cx);
    assert!(cx.update(|_window, cx| workspace.read(cx).can_split(a.entity_id())));
}

/// A terminal asked to move and still waiting for its shell (a program is
/// running) feeds, when it gains focus, where it is going, not where it
/// still is: the pane that moved it is not sent back.
#[gpui::test]
fn a_terminal_waiting_to_move_feeds_where_it_is_going(cx: &mut TestAppContext) {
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
/// feeds its move on all the same: the shell is asked once it is up, and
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

/// The panes offered to feed are those whose kind takes what is fed: a
/// directory, file panes, terminals and previews, not a file log; a
/// cursor, previews alone. A pane asked to feed what its kind has not is
/// told so, and nothing is offered.
#[gpui::test]
fn the_panes_offered_are_those_that_take_what_is_fed(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(
        cx,
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ terminal = { dir = "/usr", shell = "@cat@" } }] },
          { tabs = [{ preview = {} }, { log = {} }] },
        ]
        "#,
    );
    let ids = group_panels(&workspace, cx);
    let (files, terminal) = (ids[0], ids[1]);
    let offered = |cx: &mut VisualTestContext| {
        cx.update(|_window, cx| {
            workspace
                .read(cx)
                .palette()
                .map(|palette| palette.titles(cx))
                .unwrap_or_default()
        })
    };
    let close = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| workspace.update(cx, |w, cx| w.close_palette(window, cx)));
    };

    cx.dispatch_action(FeedDirectory(terminal.into()));
    cx.run_until_parked();
    let rows = offered(cx);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[0].contains("File pane"), "{rows:?}");
    assert!(rows[1].contains("Preview"), "not the file log: {rows:?}");
    close(cx);

    cx.dispatch_action(FeedCursor(files.into()));
    cx.run_until_parked();
    let rows = offered(cx);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].contains("Preview"), "{rows:?}");
    close(cx);

    cx.dispatch_action(FeedCursor(terminal.into()));
    cx.run_until_parked();
    assert!(offered(cx).is_empty(), "nothing offered");
    let notice = cx.update(|_window, cx| {
        workspace
            .read(cx)
            .notice
            .as_ref()
            .map(|notice| notice.text.to_string())
    });
    assert_eq!(
        notice.as_deref(),
        Some("a terminal has no `cursor` to feed")
    );
}
