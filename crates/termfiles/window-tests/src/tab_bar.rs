//! What is along the top of a docked group: its tabs, or its one pane's
//! title.

use super::*;

/// One pane above a group of three tabs, the first shown. The tabs are away
/// from the window's top, where a drop goes beside a whole split instead.
const STACK: &str = r#"
    version = 1
    [root]
    split = "vertical"
    children = [
      { tabs = [{ files = { dir = "/" } }] },
      { tabs = [{ files = { dir = "/" } }, { log = {} }, { preview = {} }] },
    ]
"#;

/// The tabs of the group `nth`, in order.
fn tabs(workspace: &Entity<Workspace>, nth: usize, cx: &mut VisualTestContext) -> Vec<PanelId> {
    cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        let node = tab_groups(workspace.dock.read(cx))[nth];
        workspace.group_contents(node, cx).expect("the group")
    })
}

fn bounds(selector: &'static str, cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
    redraw(cx);
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} drawn"))
}

#[gpui::test]
fn clicking_a_tab_shows_its_pane(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, STACK);
    let second = tabs(&workspace, 1, cx)[1];
    let at = bounds("tab-1", cx).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(PanelId::from(group_panels(&workspace, cx)[1]), second);
}

#[gpui::test]
fn a_tab_dropped_on_another_goes_before_it(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, STACK);
    let before = tabs(&workspace, 1, cx);
    let (from, to) = (bounds("tab-2", cx).center(), bounds("tab-1", cx).center());
    drag_and_release(cx, from, to, Modifiers::none());
    assert_eq!(tabs(&workspace, 1, cx), [before[0], before[2], before[1]]);
}

#[gpui::test]
fn a_tab_dropped_past_the_last_goes_last(cx: &mut TestAppContext) {
    let (workspace, _, cx) = workspace_from(cx, STACK);
    let before = tabs(&workspace, 1, cx);
    let (from, to) = (
        bounds("tab-0", cx).center(),
        bounds("after-tabs", cx).center(),
    );
    drag_and_release(cx, from, to, Modifiers::none());
    assert_eq!(tabs(&workspace, 1, cx), [before[1], before[2], before[0]]);
}

/// A lone pane is dragged by any part of its title, and its name is by the
/// pointer even where that is far from where the title has it.
#[gpui::test]
fn a_dragged_pane_shows_its_name_by_the_pointer(cx: &mut TestAppContext) {
    let (_workspace, _, cx) = workspace_from(cx, STACK);
    let title = bounds("title-rest", cx);
    let grab = gpui::Point::new(title.right() - px(8.0), title.center().y);
    cx.simulate_mouse_down(grab, MouseButton::Left, Modifiers::none());
    let to = grab - gpui::Point::new(px(60.0), px(0.0));
    for x in [20.0, 40.0, 60.0] {
        cx.simulate_mouse_move(
            grab - gpui::Point::new(px(x), px(0.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        cx.run_until_parked();
    }
    let card = bounds("tab-preview", cx);
    let away = card.origin - to;
    assert!(
        (0.0..30.0).contains(&f32::from(away.x)) && (0.0..30.0).contains(&f32::from(away.y)),
        "{away:?} from the pointer"
    );
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
}

/// More tabs than the bar has room for: it starts scrolled to the one shown,
/// with the `+` after the tabs still there.
#[gpui::test]
fn the_shown_tab_starts_in_view(cx: &mut TestAppContext) {
    let many = "{ preview = {} }, ".repeat(40);
    let text = format!(
        "version = 1\n[root]\ntabs = [{many}{{ files = {{ dir = \"/\", shown = true }} }}]"
    );
    let (_workspace, _, cx) = workspace_from(cx, &text);
    let plus = bounds("new-tab-button", cx);
    let (shown, float) = (bounds("tab-40", cx), bounds("title-float", cx));
    assert!(
        shown.left() >= px(0.0) && shown.right() <= plus.left() && plus.right() <= float.left(),
        "{shown:?}"
    );
}

/// The × is in the shown tab alone, closes its pane, and goes to the tab
/// shown next, no tab having moved for it.
#[gpui::test]
fn the_shown_tab_has_the_close_button(cx: &mut TestAppContext) {
    const TABS: &str = r#"
        version = 1
        [root]
        tabs = [{ files = { dir = "/" } }, { log = {} }, { preview = {} }]
    "#;
    let (workspace, _, cx) = workspace_from(cx, TABS);
    let before = tabs(&workspace, 0, cx);
    let (first, second) = (bounds("tab-0", cx), bounds("tab-1", cx));
    assert!(first.contains(&bounds("title-close", cx).center()));

    cx.simulate_click(second.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(bounds("tab-1", cx), second, "where it was");
    let (last, plus) = (bounds("tab-2", cx), bounds("new-tab-button", cx));
    let after = f32::from(plus.left() - last.right());
    assert!(
        (0.0..10.0).contains(&after),
        "the `+` is right after the tabs"
    );
    let close = bounds("title-close", cx).center();
    assert!(second.contains(&close));

    cx.simulate_click(close, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(tabs(&workspace, 0, cx), [before[0], before[2]]);
}

/// A lone pane's × is beside its title; an immutable group has none.
#[gpui::test]
fn a_lone_pane_has_its_close_button_unless_immutable(cx: &mut TestAppContext) {
    const LONE: &str = r#"
        version = 1
        [root]
        tabs = [{ files = { dir = "/" } }]
    "#;
    let (_workspace, _, cx) = workspace_from(cx, LONE);
    let plus = bounds("new-tab-button", cx);
    let (close, rest) = (bounds("title-close", cx), bounds("title-rest", cx));
    assert!(
        close.right() <= plus.left() && plus.right() <= rest.left() && rest.size.width > px(200.0)
    );

    let locked = LONE.replace("[root]", "[root]\nimmutable = true");
    let (_workspace, _, cx) = workspace_from(cx, &locked);
    redraw(cx);
    assert!(cx.debug_bounds("title-lock").is_some());
    assert!(cx.debug_bounds("title-close").is_none());
    assert!(cx.debug_bounds("new-tab-button").is_none());
}

/// With `[theme.title] new-tab-button` off, no bar has the `+`, over tabs or a
/// lone pane, but that of a group kept with no tab left.
#[gpui::test]
fn the_new_tab_button_can_be_left_out(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let mut settings = termfiles_ui::settings::Settings::default();
        settings.theme.title_new_tab_button = false;
        termfiles_ui::settings::install(cx, settings)
    });
    for tabs in [
        r#"tabs = [{ files = { dir = "/" } }]"#,
        r#"tabs = [{ files = { dir = "/" } }, { log = {} }]"#,
    ] {
        let (_workspace, _, cx) = workspace_from(cx, &format!("version = 1\n[root]\n{tabs}"));
        redraw(cx);
        assert!(cx.debug_bounds("title-close").is_some(), "{tabs}");
        assert!(cx.debug_bounds("new-tab-button").is_none(), "{tabs}");
    }
    const EMPTY: &str = r#"
        version = 1
        [root]
        split = "horizontal"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { keep = true, tabs = [] },
        ]
    "#;
    let (_workspace, _, cx) = workspace_from(cx, EMPTY);
    let plus = bounds("new-tab-button", cx);
    let lone = bounds("title-close", cx);
    assert!(plus.left() > lone.right(), "the empty group's: {plus:?}");
}

/// With `[theme.title] hide-alone`, a group of one pane has no bar, and has
/// one again once a tab is dropped on it (with Shift, on its middle), while the
/// group the tab left loses its own.
#[gpui::test]
fn a_lone_pane_can_go_without_its_bar(cx: &mut TestAppContext) {
    const TWO: &str = r#"
        version = 1
        [root]
        split = "vertical"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ log = {} }, { preview = {} }] },
        ]
    "#;
    cx.update(|cx| {
        let mut settings = termfiles_ui::settings::Settings::default();
        settings.theme.title_hide_alone = true;
        termfiles_ui::settings::install(cx, settings)
    });
    let (workspace, _, cx) = workspace_from(cx, TWO);
    redraw(cx);
    assert!(
        cx.debug_bounds("title").is_none(),
        "no bar over the lone pane"
    );
    let lone = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        let node = tab_groups(workspace.dock.read(cx))[0];
        workspace.dock_shared.bounds(node).expect("drawn")
    });
    assert!(!lone.contains(&bounds("tab-0", cx).center()));

    let grab = bounds("tab-0", cx).center();
    drag_and_release(cx, grab, lone.center(), Modifiers::shift());
    assert_eq!(tabs(&workspace, 0, cx).len(), 2);
    assert_eq!(tabs(&workspace, 1, cx).len(), 1);
    assert!(lone.contains(&bounds("tab-1", cx).center()), "a bar again");
    assert!(cx.debug_bounds("title").is_none(), "none over the one left");
}

/// A group zooms in and out without its bar: by the palette's command, for
/// the group with focus, and by its action for a group named.
#[gpui::test]
fn a_group_zooms_without_its_bar(cx: &mut TestAppContext) {
    use termfiles_ui::actions::workspace::{ToggleZoom, ToggleZoomGroup};
    cx.update(|cx| {
        let mut settings = termfiles_ui::settings::Settings::default();
        settings.theme.title_hide_alone = true;
        termfiles_ui::settings::install(cx, settings)
    });
    let (workspace, _, cx) = workspace_from(cx, STACK);
    let zoomed = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| workspace.read(cx).dock.read(cx).zoomed_group())
    };
    let (node, focus) = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        let node = tab_groups(workspace.dock.read(cx))[0];
        let pane = workspace.group_contents(node, cx).expect("the group")[0];
        let pane = workspace.dock.read(cx).panel(pane).expect("its pane");
        let pane = pane.view().entity_id();
        (node, workspace.panel(pane, cx).expect("its pane").focus(cx))
    });
    cx.update(|window, cx| focus.focus(window, cx));
    cx.run_until_parked();

    cx.dispatch_action(ToggleZoom);
    cx.run_until_parked();
    assert_eq!(zoomed(cx), Some(node));
    cx.dispatch_action(ToggleZoom);
    cx.run_until_parked();
    assert_eq!(zoomed(cx), None);

    cx.dispatch_action(ToggleZoomGroup(node.into()));
    cx.run_until_parked();
    assert_eq!(zoomed(cx), Some(node));
}

/// A pane with no bar is dragged by the strip along its top, onto another
/// group's tabs, as its title would be.
#[gpui::test]
fn a_pane_with_no_bar_drags_by_its_top(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let mut settings = termfiles_ui::settings::Settings::default();
        settings.theme.title_hide_alone = true;
        termfiles_ui::settings::install(cx, settings)
    });
    const TWO: &str = r#"
        version = 1
        [root]
        split = "vertical"
        children = [
          { tabs = [{ files = { dir = "/" } }] },
          { tabs = [{ log = {} }, { preview = {} }] },
        ]
    "#;
    let (workspace, _, cx) = workspace_from(cx, TWO);
    let grip = bounds("pane-grip", cx);
    let lone = cx.update(|_, cx| {
        let workspace = workspace.read(cx);
        let node = tab_groups(workspace.dock.read(cx))[0];
        workspace.dock_shared.bounds(node).expect("drawn")
    });
    assert!(lone.contains(&grip.center()) && grip.size.height < px(10.0));
    let moved = tabs(&workspace, 0, cx)[0];
    let before = tabs(&workspace, 1, cx);

    let to = bounds("tab-1", cx).center();
    drag_and_release(cx, grip.center(), to, Modifiers::none());
    let groups = cx.update(|_, cx| tab_groups(workspace.read(cx).dock.read(cx)).len());
    assert_eq!(groups, 1, "the group it left is gone");
    assert_eq!(tabs(&workspace, 0, cx), [before[0], moved, before[1]]);
}

/// A terminal dragged by the strip along its top selects nothing: the press
/// is the drag's alone.
#[gpui::test]
fn dragging_a_terminal_by_its_top_selects_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let mut settings = termfiles_ui::settings::Settings::default();
        settings.theme.title_hide_alone = true;
        termfiles_ui::settings::install(cx, settings)
    });
    const BESIDE: &str = r#"
        version = 1
        [root]
        split = "vertical"
        children = [
          { tabs = [{ terminal = { shell = "@cat@" } }] },
          { tabs = [{ log = {} }, { preview = {} }] },
        ]
    "#;
    let (workspace, _, cx) = workspace_from(cx, BESIDE);
    let terminal = terminals(&workspace, cx).remove(0);
    cx.update(|_, cx| {
        terminal.update(cx, |panel, cx| {
            panel.pane.update(cx, |pane, cx| {
                pane.send(
                    termfiles_terminal_protocol::Command::Feed(
                        b"one\r\ntwo\r\nthree\r\nfour".to_vec(),
                    ),
                    cx,
                )
            })
        })
    });
    let grip = bounds("pane-grip", cx).center();
    // Down over the text, as a selection would go, then back to drop it
    // where it was.
    let over = gpui::Point::new(px(4.0), grip.y + px(60.0));
    cx.simulate_mouse_down(grip, MouseButton::Left, Modifiers::none());
    // Twice: a terminal hears a drag from the frame after the press.
    for _ in 0..2 {
        cx.simulate_mouse_move(over, Some(MouseButton::Left), Modifiers::none());
        cx.run_until_parked();
    }
    assert_eq!(selected_text(&terminal, cx), None);
    cx.simulate_mouse_up(over, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(selected_text(&terminal, cx), None);
}
