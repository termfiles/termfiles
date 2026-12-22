//! Panes linked from one's right-click menu or by a layout, terminals and
//! file panes in any mix: what opens, and how each follows the others.

use super::*;
use gpui::EntityId;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use termfiles_protocol::layout;
use termfiles_ui::actions::workspace::{OpenLinkedFiles, OpenLinkedTerminal};
use termfiles_ui::panels::files::FilesMoved;
use termfiles_ui::settings::{Settings, TerminalSettings};

/// The palette's workspace (a file pane at `/`, then a terminal running
/// a silent `cat`), with `cat` as the configured shell too, so a linked
/// terminal opened here prints nothing either: a shell's prompt would
/// arrive from the pty's reader thread, which the test scheduler refuses.
fn workspace(
    cx: &mut TestAppContext,
) -> (
    Entity<Workspace>,
    Entity<FilesPanel>,
    Entity<TerminalPanel>,
    &mut VisualTestContext,
) {
    cx.update(|cx| {
        termfiles_ui::settings::install(
            cx,
            Settings {
                terminal: TerminalSettings {
                    shell: Some(crate::test_programs::CAT.into()),
                    ..TerminalSettings::default()
                },
                ..Settings::default()
            },
        )
    });
    super::palette::workspace_with_text(cx, b"")
}

fn files_panels(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<Entity<FilesPanel>> {
    cx.update(|_window, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        tab_groups(dock)
            .into_iter()
            .filter_map(|group| active_panel_of(dock, group))
            .filter_map(|panel| dock.panel(panel)?.view().downcast::<FilesPanel>().ok())
            .collect()
    })
}

fn terminal_panels(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<Entity<TerminalPanel>> {
    cx.update(|_window, cx| {
        let dock = workspace.read(cx).dock.read(cx);
        tab_groups(dock)
            .into_iter()
            .filter_map(|group| active_panel_of(dock, group))
            .filter_map(|panel| dock.panel(panel)?.view().downcast::<TerminalPanel>().ok())
            .collect()
    })
}

/// Open a file pane linked with `source`, as its menu item does, and
/// hand back the new pane.
fn open_linked_files(
    workspace: &Entity<Workspace>,
    source: EntityId,
    cx: &mut VisualTestContext,
) -> Entity<FilesPanel> {
    let before = files_panels(workspace, cx);
    cx.dispatch_action(OpenLinkedFiles(source.into()));
    cx.run_until_parked();
    files_panels(workspace, cx)
        .into_iter()
        .find(|files| !before.contains(files))
        .expect("a new file pane")
}

/// Open a terminal linked with `source`, as its menu item does, and hand
/// back the new terminal.
fn open_linked_terminal(
    workspace: &Entity<Workspace>,
    source: EntityId,
    cx: &mut VisualTestContext,
) -> Entity<TerminalPanel> {
    let before = terminal_panels(workspace, cx);
    cx.dispatch_action(OpenLinkedTerminal(source.into()));
    cx.run_until_parked();
    terminal_panels(workspace, cx)
        .into_iter()
        .find(|terminal| !before.contains(terminal))
        .expect("a new terminal")
}

/// The number of `terminal`'s link, while it has someone to follow.
fn terminal_link(terminal: &Entity<TerminalPanel>, cx: &mut VisualTestContext) -> Option<u32> {
    cx.update(|_window, cx| {
        let link = terminal.read(cx).link.as_ref()?;
        link.is_live(terminal.entity_id()).then_some(link.id)
    })
}

/// The number of `files`' link, while it has someone to follow.
fn files_link(files: &Entity<FilesPanel>, cx: &mut VisualTestContext) -> Option<u32> {
    cx.update(|_window, cx| {
        let link = files.read(cx).link.as_ref()?;
        link.is_live(files.entity_id()).then_some(link.id)
    })
}

/// From a terminal's menu: a file pane opens beside it, in the shell's
/// directory, and both show the same link number.
#[gpui::test]
fn a_terminal_opens_a_linked_file_pane(cx: &mut TestAppContext) {
    let (workspace, _files, terminal, cx) = workspace(cx);
    let linked = open_linked_files(&workspace, terminal.entity_id(), cx);

    assert_eq!(group_panels(&workspace, cx).len(), 3, "a group of its own");
    assert_eq!(
        group_panels(&workspace, cx)[2],
        linked.entity_id(),
        "right of the terminal's group"
    );
    assert_eq!(
        cwd_of(&linked, cx),
        PathBuf::from("/"),
        "where the shell is"
    );
    let link = terminal_link(&terminal, cx);
    assert!(link.is_some());
    assert_eq!(link, files_link(&linked, cx), "the same link at both ends");
}

/// The shell's moves reach its linked file pane, and only that one.
#[gpui::test]
fn a_linked_file_pane_follows_the_shell(cx: &mut TestAppContext) {
    let (workspace, files, terminal, cx) = workspace(cx);
    let linked = open_linked_files(&workspace, terminal.entity_id(), cx);

    cx.update(|_window, cx| {
        terminal.update(cx, |_, cx| cx.emit(TerminalMoved(PathBuf::from("/tmp"))))
    });
    cx.run_until_parked();
    assert_eq!(cwd_of(&linked, cx), PathBuf::from("/tmp"));
    assert_eq!(
        cwd_of(&files, cx),
        PathBuf::from("/"),
        "an unlinked pane stays"
    );
}

/// From a file pane's menu: a terminal opens beside it, in its
/// directory, linked with it.
#[gpui::test]
fn a_file_pane_opens_a_linked_terminal(cx: &mut TestAppContext) {
    let (workspace, files, _terminal, cx) = workspace(cx);
    cx.update(|window, cx| files.read(cx).focus.clone().focus(window, cx));
    let linked = open_linked_terminal(&workspace, files.entity_id(), cx);

    assert_eq!(
        group_panels(&workspace, cx)[1],
        linked.entity_id(),
        "right of the file pane's group"
    );
    let start = cx.update(|_window, cx| linked.read(cx).start_dir.clone());
    assert_eq!(start.as_deref(), Some(Path::new("/")));
    assert!(files_link(&files, cx).is_some());
    assert_eq!(terminal_link(&linked, cx), files_link(&files, cx));
}

/// Panes of one kind link too, and a pane opened from a linked one joins
/// its group: here two file panes and a terminal. A move by any reaches
/// all the others, and a pane outside the group stays.
#[gpui::test]
fn a_link_holds_any_number_of_panes(cx: &mut TestAppContext) {
    let (workspace, files, terminal, cx) = workspace(cx);
    let second = open_linked_files(&workspace, files.entity_id(), cx);
    let third = open_linked_terminal(&workspace, second.entity_id(), cx);
    let link = files_link(&files, cx);
    assert!(link.is_some());
    assert_eq!(files_link(&second, cx), link);
    assert_eq!(terminal_link(&third, cx), link, "one group, not two");
    assert_eq!(terminal_link(&terminal, cx), None);

    let id = third.entity_id().as_u64().to_string();
    assert_eq!(
        message(&workspace, &["shell-ready".into(), id.clone()], cx),
        Ok(String::new())
    );
    cx.update(|_window, cx| {
        files.update(cx, |files, cx| files.navigate_to(PathBuf::from("/tmp"), cx))
    });
    cx.run_until_parked();
    assert_eq!(cwd_of(&second, cx), PathBuf::from("/tmp"));
    assert_eq!(
        message(&workspace, &["take-cd".into(), id], cx),
        Ok("/tmp".to_string()),
        "the terminal's shell is asked too"
    );

    cx.update(|_window, cx| {
        third.update(cx, |_, cx| cx.emit(TerminalMoved(PathBuf::from("/usr"))))
    });
    cx.run_until_parked();
    assert_eq!(cwd_of(&files, cx), PathBuf::from("/usr"));
    assert_eq!(cwd_of(&second, cx), PathBuf::from("/usr"));
}

/// Two terminals link: one's move is asked of the other's shell.
#[gpui::test]
fn two_terminals_link(cx: &mut TestAppContext) {
    let (workspace, _files, terminal, cx) = workspace(cx);
    let linked = open_linked_terminal(&workspace, terminal.entity_id(), cx);
    assert!(terminal_link(&terminal, cx).is_some());
    assert_eq!(terminal_link(&linked, cx), terminal_link(&terminal, cx));

    let id = linked.entity_id().as_u64().to_string();
    message(&workspace, &["shell-ready".into(), id.clone()], cx).unwrap();
    cx.update(|_window, cx| {
        terminal.update(cx, |_, cx| cx.emit(TerminalMoved(PathBuf::from("/tmp"))))
    });
    cx.run_until_parked();
    assert_eq!(
        message(&workspace, &["take-cd".into(), id], cx),
        Ok("/tmp".to_string())
    );
}

/// A pane moved by its link does not pass the move on, so it is not sent
/// back to where it came from, nor twice to the rest.
#[gpui::test]
fn a_followed_move_is_not_passed_on(cx: &mut TestAppContext) {
    let (workspace, files, _terminal, cx) = workspace(cx);
    let second = open_linked_files(&workspace, files.entity_id(), cx);
    let reported = Rc::new(Cell::new(0));
    cx.update(|_window, cx| {
        let reported = reported.clone();
        cx.subscribe(&second, move |_, _: &FilesMoved, _| {
            reported.set(reported.get() + 1)
        })
        .detach();
    });
    cx.update(|_window, cx| {
        files.update(cx, |files, cx| files.navigate_to(PathBuf::from("/tmp"), cx))
    });
    cx.run_until_parked();
    assert_eq!(cwd_of(&second, cx), PathBuf::from("/tmp"));
    assert_eq!(reported.get(), 0);
}

/// Closing a pane takes it out of its group. The last one left stops
/// showing the link, and can start another.
#[gpui::test]
fn closing_a_pane_leaves_its_link(cx: &mut TestAppContext) {
    let (workspace, _files, terminal, cx) = workspace(cx);
    let linked = open_linked_files(&workspace, terminal.entity_id(), cx);
    let id = linked.entity_id();
    drop(linked);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| workspace.remove_panel(id, window, cx))
    });
    cx.run_until_parked();

    assert_eq!(
        terminal_link(&terminal, cx),
        None,
        "the file pane is closed, and the link with it"
    );
    open_linked_files(&workspace, terminal.entity_id(), cx);
    assert!(terminal_link(&terminal, cx).is_some());
}

fn message(
    workspace: &Entity<Workspace>,
    words: &[String],
    cx: &mut VisualTestContext,
) -> Result<String, String> {
    let reply = cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.handle_message(words, window, cx)
        })
    });
    cx.run_until_parked();
    reply
}

/// Two links and an unlinked pane, side by side: `x` a file pane and a
/// terminal, `y` two file panes.
const LINKED: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { tabs = [{ files = { dir = "/", link = "x" } }] },
      { tabs = [{ terminal = { dir = "/", shell = "@cat@", link = "x" } }] },
      { tabs = [{ files = { dir = "/", link = "y" } }] },
      { tabs = [{ files = { dir = "/", link = "y" } }] },
      { tabs = [{ files = { dir = "/" } }] },
    ]
"#;

/// The number of the link the panel `panel` is in, while it has someone
/// to follow.
fn link_of(
    workspace: &Entity<Workspace>,
    panel: EntityId,
    cx: &mut VisualTestContext,
) -> Option<u32> {
    cx.update(|_window, cx| {
        let view = workspace
            .read(cx)
            .dock
            .read(cx)
            .panel(PanelId::from(panel))?
            .view();
        let link = match view.downcast::<TerminalPanel>() {
            Ok(terminal) => terminal.read(cx).link.clone(),
            Err(view) => view.downcast::<FilesPanel>().ok()?.read(cx).link.clone(),
        }?;
        link.is_live(panel).then_some(link.id)
    })
}

/// The link names a save would write, pane by pane in reading order.
fn saved_links(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> Vec<Option<String>> {
    fn collect(node: &layout::Node, found: &mut Vec<Option<String>>) {
        match node {
            layout::Node::Tabs(layout::Group { tabs, .. }) => {
                found.extend(tabs.iter().map(|tab| tab.pane()?.link.clone()))
            }
            layout::Node::Split { children, .. } => {
                for (_, child) in children {
                    collect(child, found);
                }
            }
        }
    }
    let root = cx
        .update(|_window, cx| workspace.read(cx).layout_root(cx))
        .expect("a root");
    let mut found = Vec::new();
    collect(&root, &mut found);
    found
}

/// The panes a layout gives one name are linked, each name a group of
/// its own; a save writes them back, named 1 and 2 in reading order.
#[gpui::test]
fn a_layout_links_panes_and_a_save_keeps_the_links(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, LINKED);
    let panels = group_panels(&workspace, cx);
    let links: Vec<_> = panels
        .iter()
        .map(|panel| link_of(&workspace, *panel, cx))
        .collect();
    assert!(links[0].is_some());
    assert_eq!(links[1], links[0], "x: the file pane and the terminal");
    assert!(links[2].is_some());
    assert_eq!(links[3], links[2], "y: the two file panes");
    assert_ne!(links[2], links[0], "two links, not one");
    assert_eq!(links[4], None);

    let one = Some("1".to_string());
    let two = Some("2".to_string());
    assert_eq!(
        saved_links(&workspace, cx),
        [one.clone(), one, two.clone(), two, None]
    );
}

/// A pane whose link has nobody else left in the dock is saved without
/// it: the others float, which a layout leaves out.
#[gpui::test]
fn a_link_with_its_others_afloat_is_not_saved(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, LINKED);
    let panels = group_panels(&workspace, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.float_panel(panels[3], window, cx)
        })
    });
    cx.run_until_parked();

    let one = Some("1".to_string());
    assert_eq!(saved_links(&workspace, cx), [one.clone(), one, None, None]);
}

/// A linked file pane's move waits in the terminal for its shell to take,
/// once the shell has said it runs the script, and is taken once.
#[gpui::test]
fn a_shell_takes_the_file_panes_move(cx: &mut TestAppContext) {
    let (workspace, _files, terminal, cx) = workspace(cx);
    let linked = open_linked_files(&workspace, terminal.entity_id(), cx);
    let id = terminal.entity_id().as_u64().to_string();
    let say = |words: &[&str]| {
        words
            .iter()
            .map(|word| word.to_string())
            .collect::<Vec<_>>()
    };
    let move_files = |dir: &str, cx: &mut VisualTestContext| {
        cx.update(|_window, cx| {
            linked.update(cx, |files, cx| files.navigate_to(PathBuf::from(dir), cx))
        });
        cx.run_until_parked();
    };

    move_files("/tmp", cx);
    assert_eq!(
        message(&workspace, &say(&["take-cd", &id]), cx),
        Ok(String::new()),
        "nothing is asked of a shell that has not said it runs the script"
    );

    assert_eq!(
        message(&workspace, &say(&["shell-ready", &id]), cx),
        Ok(String::new())
    );
    move_files("/usr", cx);
    move_files("/var", cx);
    assert_eq!(
        message(&workspace, &say(&["take-cd", &id]), cx),
        Ok("/var".to_string()),
        "the latest move"
    );
    assert_eq!(
        message(&workspace, &say(&["take-cd", &id]), cx),
        Ok(String::new()),
        "taken once"
    );
    assert!(
        message(&workspace, &say(&["take-cd", "999999"]), cx)
            .is_err_and(|err| err.contains("no terminal"))
    );
}
