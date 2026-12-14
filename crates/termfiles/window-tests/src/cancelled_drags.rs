//! Esc during a drag cancels it: whatever was dragged stays where it
//! was, and the release that follows drops nothing.

use super::file_drops::Scratch;
use super::*;
use gpui::{Bounds, Pixels};

/// Press at `from`, drag to `to` in steps, press Esc there, then release:
/// a drag cancelled before its drop.
pub fn drag_escape_release(
    cx: &mut VisualTestContext,
    from: gpui::Point<Pixels>,
    to: gpui::Point<Pixels>,
    modifiers: Modifiers,
) {
    cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
    cx.run_until_parked();
    for step in 1..=6 {
        let t = step as f32 / 6.0;
        let at = gpui::Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        cx.simulate_mouse_move(at, Some(MouseButton::Left), modifiers);
        cx.run_until_parked();
    }
    assert!(
        cx.update(|_, cx| cx.has_active_drag()),
        "the drag is under way"
    );
    cx.simulate_keystrokes("escape");
    assert!(!cx.update(|_, cx| cx.has_active_drag()), "Esc cancelled it");
    cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
    cx.run_until_parked();
}

#[gpui::test]
fn esc_lets_go_of_a_dragged_file(cx: &mut TestAppContext) {
    let dir = Scratch::new("escape");
    let (_workspace, _, cx) = workspace_from(cx, &dir.layout());
    let at = |selector: String, cx: &mut VisualTestContext| {
        cx.debug_bounds(selector.leak()).expect("drawn").center()
    };
    let from = at(format!("file-row {}", dir.path("a/note").display()), cx);
    let to = at(format!("files-header {}", dir.path("b").display()), cx);

    drag_escape_release(cx, from, to, Modifiers::none());

    assert!(dir.path("a/note").exists(), "the file stayed");
    assert!(!dir.path("b/note").exists(), "and was not dropped");
}

#[gpui::test]
fn esc_lets_go_of_a_dragged_tab(cx: &mut TestAppContext) {
    let dir = Scratch::new("escape-tab");
    let (workspace, _, cx) = workspace_from(cx, &dir.layout());
    let groups: Vec<Bounds<Pixels>> = cx.update(|_window, cx| {
        let workspace = workspace.read(cx);
        tab_groups(workspace.dock.read(cx))
            .into_iter()
            .map(|node| workspace.dock_shared.bounds(node).expect("drawn"))
            .collect()
    });
    let close = cx.debug_bounds("title-button-×").expect("a tab drawn");
    let own = groups
        .iter()
        .find(|each| each.contains(&close.center()))
        .expect("the × is in a group");
    let grab = groups[0].origin + gpui::Point::new(px(24.0), close.center().y - own.top());

    drag_escape_release(cx, grab, groups[1].center(), Modifiers::none());

    let sizes = cx.update(|_window, cx| group_sizes(workspace.read(cx).dock.read(cx)));
    assert_eq!(sizes, vec![1, 1], "the tab stayed in its own group");
    assert!(
        cx.update(|_window, cx| workspace.read(cx).drag.wide.is_none()),
        "and no wide drop is left showing"
    );
}

/// A floating pane dragged by its title bar, Shift held to dock it, goes
/// back where it was grabbed and stays afloat.
#[gpui::test]
fn esc_puts_a_dragged_floating_pane_back(cx: &mut TestAppContext) {
    let (workspace, cx) = super::floating::floating_over_dock(cx);
    let origin = cx.update(|_window, cx| workspace.read(cx).floating[0].origin);
    let viewport = cx.update(|window, _| window.viewport_size());
    let title = cx.debug_bounds("floating-title").expect("a title bar");
    let grab = gpui::Point::new(title.origin.x + px(60.0), title.origin.y + px(14.0));
    let target = gpui::Point::new(px(180.0), viewport.height * 0.5);

    drag_escape_release(cx, grab, target, Modifiers::shift());

    let (floating, sizes) = cx.update(|_window, cx| {
        let workspace = workspace.read(cx);
        (
            workspace
                .floating
                .iter()
                .map(|floating| floating.origin)
                .collect::<Vec<_>>(),
            group_sizes(workspace.dock.read(cx)),
        )
    });
    assert_eq!(floating, vec![origin], "afloat, where it was");
    assert_eq!(sizes, vec![1, 1], "and the dock is untouched");
}
