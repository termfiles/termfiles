//! Showing what a pane feeds and what feeds it, over the panes.

use super::*;
use termfiles_ui::actions::workspace::{
    FloatPanel, OpenCommandPalette, ShowFeeds, ToggleZoomGroup,
};

/// A file pane feeding a terminal its directory and a preview both things,
/// one of them only when focused last; the terminal feeding it back; and a
/// file pane apart. The preview is behind another tab where `behind` says.
fn layout(behind: bool) -> String {
    let preview = r#"{ preview = { name = "p" } }"#;
    let tabs = if behind {
        format!(r#"{{ files = {{ dir = "/", name = "front" }} }}, {preview}"#)
    } else {
        preview.to_string()
    };
    format!(
        r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          {{ tabs = [{{ files = {{ dir = "/tmp", name = "f", feeds = [
              {{ dir = ["t"] }},
              {{ cursor = ["p"], only = "last-focused" }},
          ] }} }}] }},
          {{ tabs = [{{ terminal = {{ dir = "/usr", shell = "@cat@", name = "t", feeds = [{{ dir = ["f"] }}] }} }}] }},
          {{ tabs = [{tabs}] }},
          {{ tabs = [{{ files = {{ dir = "/usr", name = "apart" }} }}] }},
        ]
        "#
    )
}

/// What the card over each pane says, a heading and then its lines, the
/// pane chosen first; none while no feeds are shown.
fn cards(
    workspace: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Vec<(EntityId, Vec<String>)> {
    redraw(cx);
    cx.update(|_, cx| {
        workspace
            .read(cx)
            .feed_cards(cx)
            .into_iter()
            .map(|card| {
                let said = card.sections.into_iter().flat_map(|section| {
                    std::iter::once(section.heading)
                        .chain(section.lines)
                        .map(|line| line.to_string())
                });
                (card.pane, said.collect())
            })
            .collect()
    })
}

/// Whether a card is drawn over `pane`.
fn drawn(pane: EntityId, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(format!("feed-card {pane}").leak())
        .is_some()
}

fn show(pane: EntityId, cx: &mut VisualTestContext) {
    cx.dispatch_action(ShowFeeds(pane.into()));
    cx.run_until_parked();
    redraw(cx);
}

#[gpui::test]
fn each_pane_a_feed_joins_says_what_it_carries(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &layout(false));
    let [f, t, p, apart] = group_panels(&workspace, cx)[..] else {
        panic!("four panes");
    };
    assert_eq!(cards(&workspace, cx), [], "none until asked for");

    show(f, cx);
    let said = |lines: &[&str]| names(lines);
    assert_eq!(
        cards(&workspace, cx),
        [
            (f, said(&["The pane chosen"])),
            (
                t,
                said(&[
                    "Fed by the pane chosen",
                    "The directory",
                    "Feeds the pane chosen",
                    "The directory",
                ])
            ),
            (
                p,
                said(&[
                    "Fed by the pane chosen",
                    "The entry under the cursor, only when this pane is the one focused last",
                ])
            ),
        ]
    );
    assert!(drawn(f, cx) && drawn(t, cx) && drawn(p, cx));
    assert!(!drawn(apart, cx), "no feed joins it");

    // From the other end: a pane that is only fed.
    show(p, cx);
    assert_eq!(
        cards(&workspace, cx),
        [
            (p, said(&["The pane chosen"])),
            (
                f,
                said(&[
                    "Feeds the pane chosen",
                    "The entry under the cursor, only when the pane chosen is the one focused last",
                ])
            ),
        ]
    );
    assert!(!drawn(t, cx), "the ones shown before are gone");
    show(p, cx);
    assert_eq!(cards(&workspace, cx), [], "asked for again: taken away");
}

/// Esc and a click each take the cards away, the click reaching nothing
/// under them; so does opening the palette.
#[gpui::test]
fn esc_a_click_or_the_palette_takes_them_away(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &layout(false));
    cx.update(|window, _| window.activate_window());
    let ids = group_panels(&workspace, cx);
    let (f, t) = (ids[0], ids[1]);
    let focused = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let workspace = workspace.read(cx);
            workspace.focused_panel(window, cx).map(|panel| panel.id())
        })
    };
    let before = focused(cx);
    let other = if before == Some(t) { f } else { t };

    show(f, cx);
    cx.simulate_keystrokes("escape");
    redraw(cx);
    assert!(!drawn(f, cx), "Esc");

    show(f, cx);
    let card = cx
        .debug_bounds(format!("feed-card {other}").leak())
        .expect("a card");
    cx.simulate_click(card.center(), Modifiers::none());
    redraw(cx);
    assert!(!drawn(f, cx), "a click");
    assert_eq!(focused(cx), before, "which the pane under it did not get");
    cx.simulate_click(card.center(), Modifiers::none());
    assert_eq!(focused(cx), Some(other), "the next one it does");

    show(f, cx);
    cx.dispatch_action(OpenCommandPalette);
    redraw(cx);
    assert!(!drawn(f, cx), "the palette");
    cx.simulate_keystrokes("escape");
    redraw(cx);
    assert!(!drawn(f, cx), "and they do not come back after it");
}

/// A pane behind another tab, or behind a zoomed group, has no card, so the
/// card of the pane chosen names it.
#[gpui::test]
fn a_pane_off_the_screen_is_named_on_the_card_of_the_one_chosen(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &layout(true));
    let ids = group_panels(&workspace, cx);
    let (f, t, p) = (ids[0], ids[1], ids[3]);
    // Not the terminal, where it starts: the zoom below takes that away, and
    // an action goes from where focus is drawn.
    cx.update(|window, cx| {
        let files = workspace.read(cx).panel(f, cx).expect("a pane");
        files.focus(cx).focus(window, cx);
    });

    show(f, cx);
    let shown = cards(&workspace, cx);
    assert_eq!(shown.len(), 2, "{shown:?}");
    let said = &shown[0].1;
    assert_eq!(said[1], "Also feeds, not on screen");
    assert!(
        said[2].ends_with(": The entry under the cursor, only when it is the one focused last"),
        "{said:?}"
    );

    let node = cx.update(|_, cx| workspace.read(cx).group_of(PanelId::from(f), cx));
    let node = node.expect("f's group");
    cx.dispatch_action(ToggleZoomGroup(node.into()));
    let shown = cards(&workspace, cx);
    assert_eq!(shown.len(), 1, "the terminal is behind it: {shown:?}");
    let said = &shown[0].1;
    assert_eq!(said.len(), 6, "{said:?}");
    assert_eq!(said[4], "Also fed by, not on screen");
    assert!(said[5].starts_with("Terminal"), "{said:?}");

    // Nowhere to show the feeds of one that is off the screen itself.
    show(t, cx);
    let notice = cx.update(|_, cx| {
        let notice = workspace.read(cx).notice.as_ref();
        notice.map(|notice| notice.text.to_string())
    });
    assert!(notice.expect("a notice").contains("not on screen"));
    assert!(!drawn(t, cx) && !drawn(p, cx));
}

#[gpui::test]
fn a_floating_pane_has_its_card_too(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &layout(false));
    let ids = group_panels(&workspace, cx);
    let (f, t) = (ids[0], ids[1]);
    cx.dispatch_action(FloatPanel(t.into()));
    cx.run_until_parked();
    show(f, cx);
    assert!(drawn(f, cx) && drawn(t, cx));
}

#[gpui::test]
fn a_pane_with_no_feeds_says_so(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, &layout(false));
    let apart = group_panels(&workspace, cx)[3];
    show(apart, cx);
    assert_eq!(cards(&workspace, cx), []);
    let notice = cx.update(|_, cx| {
        let notice = workspace.read(cx).notice.as_ref();
        notice.map(|notice| notice.text.to_string())
    });
    assert_eq!(
        notice.as_deref(),
        Some("File pane in /usr feeds no pane, and no pane feeds it")
    );
}
