//! The palette lies over the panes, which do not take the mouse while
//! it is open.

use super::*;

/// How far down the file pane's list has scrolled, in pixels.
fn scrolled(workspace: &Entity<Workspace>, cx: &mut VisualTestContext) -> f32 {
    let files = file_panels(workspace, cx).remove(0);
    cx.update(|_window, cx| {
        let offset = files
            .read(cx)
            .pane
            .read(cx)
            .scroll()
            .0
            .borrow()
            .base_handle
            .offset();
        -f32::from(offset.y)
    })
}

#[gpui::test]
fn the_wheel_over_the_palette_does_not_scroll_the_pane_beneath(cx: &mut TestAppContext) {
    let dir = TempDir::new("backdrop");
    for n in 0..200 {
        std::fs::write(dir.join(format!("file-{n:03}")), "").unwrap();
    }
    let layout = format!(
        "version = 1\n[root]\ntabs = [{{ files = {{ dir = \"{}\" }} }}]\n",
        dir.display()
    );
    let (workspace, (_, height), cx) = workspace_from(cx, &layout);
    // Low on the left: over the list, and beside the palette, which is
    // narrower than the window and near its top.
    let at = gpui::point(px(20.0), px(height - 40.0));
    let wheel = |cx: &mut VisualTestContext| {
        cx.simulate_event(gpui::ScrollWheelEvent {
            position: at,
            delta: gpui::ScrollDelta::Lines(gpui::point(0.0, -10.0)),
            ..Default::default()
        });
        cx.run_until_parked();
    };

    cx.simulate_keystrokes("ctrl-shift-p");
    assert!(cx.update(|_, cx| workspace.read(cx).palette().is_some()));
    wheel(cx);
    assert_eq!(scrolled(&workspace, cx), 0.0, "the pane beneath kept still");

    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| workspace.read(cx).palette().is_none()));
    wheel(cx);
    assert!(
        scrolled(&workspace, cx) > 0.0,
        "the same wheel scrolls it now"
    );
}
