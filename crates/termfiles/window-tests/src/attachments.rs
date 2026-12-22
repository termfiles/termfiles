//! Panes attached to others: what closes with what, choosing them, and
//! keeping them in a layout.

use super::file_drops::notice;
use super::*;
use termfiles_protocol::layout;
use termfiles_ui::actions::workspace::{
    AttachTo, ShowAttachments, ShowFeeds, SplitPane, ToggleImmutableGroup,
};
use termfiles_ui::panels::attach::When;

/// A file pane attached to the terminal beside it, and an unattached
/// file pane.
const HELPER: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { tabs = [{ files = { dir = "/", attached-to = ["term"] } }] },
      { tabs = [{ terminal = { dir = "/", shell = "@cat@", name = "term" } }] },
      { tabs = [{ files = { dir = "/" } }] },
    ]
"#;

/// Three terminals in a ring: each closes with the next.
const RING: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { tabs = [{ terminal = { shell = "@cat@", name = "a", attached-to = ["b"] } }] },
      { tabs = [{ terminal = { shell = "@cat@", name = "b", attached-to = ["c"] } }] },
      { tabs = [{ terminal = { shell = "@cat@", name = "c", attached-to = ["a"] } }] },
      { tabs = [{ files = { dir = "/" } }] },
    ]
"#;

fn close(workspace: &Entity<Workspace>, panel: EntityId, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.remove_panel(panel, window, cx)
        })
    });
    cx.run_until_parked();
}

/// Closing the terminal takes the file pane attached to it, and only
/// that one; closing the file pane leaves the terminal.
#[gpui::test]
fn an_attached_pane_closes_with_its_pane_and_not_the_other_way(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, HELPER);
    let [_helper, terminal, other] = group_panels(&workspace, cx)[..] else {
        panic!("three panes");
    };
    close(&workspace, terminal, cx);
    assert_eq!(group_panels(&workspace, cx), [other], "the helper went too");

    let (workspace, _, cx) = workspace_from(cx, HELPER);
    let [helper_again, terminal_again, _] = group_panels(&workspace, cx)[..] else {
        panic!("three panes");
    };
    close(&workspace, helper_again, cx);
    assert!(
        group_panels(&workspace, cx).contains(&terminal_again),
        "the terminal stays"
    );
}

/// In a ring, closing any one closes them all, and nothing else.
#[gpui::test]
fn a_ring_closes_together(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, RING);
    let panes = group_panels(&workspace, cx);
    close(&workspace, panes[1], cx);
    assert_eq!(group_panels(&workspace, cx), [panes[3]]);
}

/// Attach To… lists the other panes, marking the ones attached already;
/// choosing one asks when to close with it.
#[gpui::test]
fn attach_to_asks_when_to_close_with_the_chosen_pane(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, HELPER);
    let [helper, terminal, other] = group_panels(&workspace, cx)[..] else {
        panic!("three panes");
    };
    let titles = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|_window, cx| {
            let palette = workspace.read(cx).palette();
            palette.map(|palette| palette.titles(cx))
        })
        .expect("the palette is open")
    };
    let choose = |row: usize, cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            workspace.update(cx, |workspace, cx| workspace.run_palette(row, window, cx))
        })
    };
    let when = |to: EntityId, cx: &mut VisualTestContext| {
        cx.update(|_window, cx| workspace.read(cx).attachments.when(helper, to))
    };

    cx.dispatch_action(AttachTo(helper.into()));
    let offered = titles(cx);
    assert_eq!(offered.len(), 2, "the others: {offered:?}");
    assert!(offered[0].starts_with("✓ Terminal"), "{offered:?}");
    assert!(offered[1].starts_with("   File pane in /"), "{offered:?}");

    choose(1, cx);
    assert_eq!(
        titles(cx),
        [
            "   As soon as it closes",
            "   Once it and every pane split from it have closed",
            "✓ Not at all",
        ]
    );
    choose(1, cx);
    assert_eq!(when(other, cx), Some(When::All));
    assert_eq!(when(terminal, cx), Some(When::Any), "as it was");

    cx.dispatch_action(AttachTo(helper.into()));
    assert!(titles(cx)[1].starts_with("◐ File pane in /"));
    choose(0, cx);
    let asked = titles(cx);
    assert!(asked[0].starts_with("✓ "), "{asked:?}");
    assert_eq!(asked[1], "   Once it and File pane in / have all closed");
    choose(2, cx);
    assert_eq!(when(terminal, cx), None, "not at all");
}

/// A file manager: folders to go to at the side, and a file pane they feed.
const SIDE: &str = r#"
    version = 1
    [root]
    split = "horizontal"
    children = [
      { size = "15%", tabs = [{ places = { feeds = [{ dir = ["files"] }], attached-to-all = ["files"] } }] },
      { tabs = [{ files = { dir = "/", name = "files" } }] },
    ]
"#;

/// Split `pane`, and give the pane that made.
fn split(workspace: &Entity<Workspace>, pane: EntityId, cx: &mut VisualTestContext) -> EntityId {
    let before = group_panels(workspace, cx);
    cx.dispatch_action(SplitPane(pane.into()));
    cx.run_until_parked();
    let after = group_panels(workspace, cx);
    let new = after.into_iter().find(|pane| !before.contains(pane));
    new.expect("a pane was made")
}

/// The side pane stays for as long as a file pane does, whichever those are
/// by then, and goes with the last.
#[gpui::test]
fn a_side_pane_closes_with_the_last_of_the_panes_split(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE);
    let [places, first] = group_panels(&workspace, cx)[..] else {
        panic!("two panes");
    };
    let second = split(&workspace, first, cx);
    close(&workspace, first, cx);
    assert_eq!(group_panels(&workspace, cx), [places, second]);

    let third = split(&workspace, second, cx);
    // Floating is not closed.
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| workspace.float_panel(third, window, cx))
    });
    cx.run_until_parked();
    close(&workspace, second, cx);
    assert_eq!(group_panels(&workspace, cx), [places], "a file pane floats");

    assert_eq!(cx.windows().len(), 1);
    close(&workspace, third, cx);
    assert!(cx.windows().is_empty(), "nothing is left in the window");
}

/// Closing the side pane leaves the file panes, and a save keeps what it
/// waits for, a pane split off included.
#[gpui::test]
fn what_a_side_pane_waits_for_is_saved_and_shown(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, SIDE);
    let [places, first] = group_panels(&workspace, cx)[..] else {
        panic!("two panes");
    };
    let alone = shown(&workspace, first, cx);
    let line = "Attached to the pane chosen";
    assert_eq!(
        alone[1],
        (places, names(&["Closes with the pane chosen", line]))
    );

    let second = split(&workspace, first, cx);
    let waiting = cards(&workspace, cx);
    assert_eq!(waiting.len(), 2, "not {second}: {waiting:?}");
    let line = format!("{line}, but only once these have closed too: File pane in /");
    assert_eq!(
        waiting[1],
        (places, names(&["Closes with the pane chosen", &line]))
    );

    let root = cx
        .update(|_window, cx| workspace.read(cx).layout_root(cx))
        .expect("a root");
    let mut waits_for = Vec::new();
    root.each_tab("root", &mut |tab, _| {
        waits_for.push((tab.name.clone(), tab.attached_to_all.clone()));
        Ok(())
    })
    .expect("no error");
    let name = |name: &str| Some(name.to_string());
    assert_eq!(
        waits_for,
        [
            (None, names(&["files", "1"])),
            (name("files"), vec![]),
            (name("1"), vec![]),
        ]
    );

    close(&workspace, places, cx);
    assert_eq!(group_panels(&workspace, cx), [first, second]);
}

/// The attachments, as a save writes them: each pane's name and what
/// it is attached to, pane by pane in reading order.
fn saved(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<(Option<String>, Vec<String>)> {
    let root = cx
        .update(|_window, cx| workspace.read(cx).layout_root(cx))
        .expect("a root");
    let mut found = Vec::new();
    let mut walk = vec![&root];
    while let Some(node) = walk.pop() {
        match node {
            layout::Node::Tabs(layout::Group { tabs, .. }) => found.extend(
                tabs.iter()
                    .filter_map(layout::GroupTab::pane)
                    .map(|tab| (tab.name.clone(), tab.attached_to.clone())),
            ),
            layout::Node::Split { children, .. } => {
                walk.extend(children.iter().rev().map(|(_, child)| child))
            }
        }
    }
    found
}

/// A save keeps the names the layout gave the panes, and reads back as
/// the same attachments.
#[gpui::test]
fn a_save_keeps_the_attachments(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, RING);
    let name = |n: &str| Some(n.to_string());
    let list = |n: &str| vec![n.to_string()];
    assert_eq!(
        saved(&workspace, cx),
        [
            (name("a"), list("b")),
            (name("b"), list("c")),
            (name("c"), list("a")),
            (None, vec![]),
        ]
    );
}

/// An attachment to a floating pane is left out of a save, since the
/// floating pane is, and so is the floating pane's name.
#[gpui::test]
fn an_attachment_to_a_floating_pane_is_not_saved(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, HELPER);
    let panes = group_panels(&workspace, cx);
    cx.update(|window, cx| {
        workspace.update(cx, |workspace, cx| {
            workspace.float_panel(panes[1], window, cx)
        })
    });
    cx.run_until_parked();
    assert_eq!(saved(&workspace, cx), [(None, vec![]), (None, vec![])]);
}

/// Show Attachments, for `pane`, and what the cards over the panes then say.
fn shown(
    workspace: &Entity<Workspace>,
    pane: EntityId,
    cx: &mut VisualTestContext,
) -> Vec<(EntityId, Vec<String>)> {
    cx.dispatch_action(ShowAttachments(pane.into()));
    cx.run_until_parked();
    cards(workspace, cx)
}

#[gpui::test]
fn each_pane_an_attachment_joins_says_what_closes_with_what(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, HELPER);
    let [helper, terminal, apart] = group_panels(&workspace, cx)[..] else {
        panic!("three panes");
    };
    let chosen = names(&["The pane chosen"]);
    let goes = names(&["Closes with the pane chosen", "Attached to the pane chosen"]);
    assert_eq!(
        shown(&workspace, terminal, cx),
        [(terminal, chosen.clone()), (helper, goes)]
    );
    assert!(drawn(terminal, cx) && drawn(helper, cx) && !drawn(apart, cx));

    let takes = names(&[
        "Closes the pane chosen with it",
        "The pane chosen is attached to this pane",
    ]);
    assert_eq!(
        shown(&workspace, helper, cx),
        [(helper, chosen), (terminal, takes)]
    );
    assert_eq!(shown(&workspace, helper, cx), [], "asked for again");

    assert_eq!(shown(&workspace, apart, cx), []);
    assert_eq!(
        notice(&workspace, cx).as_deref(),
        Some("File pane in / is attached to no pane, and no pane is attached to it")
    );
}

/// Closing one of a ring sets off the next, which the cards follow: through
/// which panes each closes, unless one on the way is kept open.
#[gpui::test]
fn the_cards_follow_a_close_from_pane_to_pane(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, RING);
    let [a, b, c, _] = group_panels(&workspace, cx)[..] else {
        panic!("four panes");
    };
    let shown_first = shown(&workspace, a, cx);
    let ids: Vec<_> = shown_first.iter().map(|(pane, _)| *pane).collect();
    assert_eq!(ids, [a, b, c], "not the pane apart");
    let (of_b, of_c) = (&shown_first[1].1, &shown_first[2].1);
    // `c` is attached to `a`, and `b` to `c`.
    assert_eq!(of_c[1], "Attached to the pane chosen");
    assert!(of_c[3].starts_with("Through Terminal"), "{of_c:?}");
    assert!(of_b[1].starts_with("Through Terminal"), "{of_b:?}");
    assert_eq!(of_b[3], "The pane chosen is attached to this pane");

    let group = cx.update(|_, cx| workspace.read(cx).group_of(PanelId::from(c), cx));
    cx.dispatch_action(ToggleImmutableGroup(group.expect("c's group").into()));
    let kept = cards(&workspace, cx);
    assert_eq!(
        kept[2].1[1],
        "Attached to the pane chosen, but kept open while its group is immutable"
    );
    assert_eq!(
        kept[1].1,
        names(&[
            "Closes the pane chosen with it",
            "The pane chosen is attached to this pane"
        ]),
        "it no longer closes, since `c` does not"
    );
}

/// A pane behind another tab is named on the card of the pane chosen, and
/// showing feeds takes the attachments' cards away.
#[gpui::test]
fn an_attached_pane_off_the_screen_is_named(cx: &mut TestAppContext) {
    let layout = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/", name = "f", feeds = [{ dir = ["g"] }], attached-to = ["t"] } }] },
          { tabs = [
              { files = { dir = "/usr", name = "g" } },
              { terminal = { dir = "/", shell = "@cat@", name = "t" } },
          ] },
        ]
    "#;
    let (workspace, _, cx) = workspace_from(cx, layout);
    let ids = group_panels(&workspace, cx);
    let (f, g) = (ids[0], ids[1]);
    let said = shown(&workspace, f, cx);
    assert_eq!(said.len(), 1, "{said:?}");
    let said = &said[0].1;
    assert_eq!(said[1], "Also close this pane with them, not on screen");
    assert!(said[2].starts_with("Terminal"), "{said:?}");
    assert!(
        said[2].ends_with(": This pane is attached to it"),
        "{said:?}"
    );

    cx.dispatch_action(ShowFeeds(f.into()));
    let said = cards(&workspace, cx);
    let ids: Vec<_> = said.iter().map(|(pane, _)| *pane).collect();
    assert_eq!(ids, [f, g]);
    assert_eq!(
        said[1].1,
        names(&["Fed by the pane chosen", "The directory"])
    );
}
