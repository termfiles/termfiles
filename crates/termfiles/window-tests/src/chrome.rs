//! The title bar's buttons, and when the dock shows a drop area.

use super::*;

/// The drop area appears for a floating drag only while Shift is held, and
/// for a tab being rearranged regardless.
///
/// The area is painted by the dock, so the rule is stated here on the two
/// facts a renderer is handed — the drag session and the modifiers — rather
/// than on the indicator the dock builds.
#[test]
fn the_drop_area_is_gated_on_shift_for_a_host_drag() {
    assert!(!drop_indicator_visible(HOST_DRAG_SESSION, false));
    assert!(drop_indicator_visible(HOST_DRAG_SESSION, true));
    // A tab's own drag is numbered from 1, and its area is never gated: the
    // gesture never asked for a modifier.
    assert!(drop_indicator_visible(1, false));
    assert!(drop_indicator_visible(7, false));
}

/// The actions a title-bar button can carry, as the label a probe records.
const CLOSE: &str = "close";
const FLOAT: &str = "float";

/// A view that stands in for the workspace: it draws one pane's title
/// buttons and records which action arrived, and for which pane.
///
/// `label` is the id the buttons carry; it is the probe's own entity id, so
/// a correct dispatch comes back with exactly that.
struct Probe {
    seen: std::rc::Rc<std::cell::Cell<Option<(&'static str, EntityId)>>>,
    focus: FocusHandle,
    docked: bool,
    label: EntityId,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = cx;
        let suffix: gpui::AnyElement = if self.docked {
            docked_title_suffix(self.label, None, &Theme::default()).into_any_element()
        } else {
            floating_title_suffix(self.label, &Theme::default()).into_any_element()
        };
        let seen_close = self.seen.clone();
        let seen_float = self.seen.clone();
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_action(
                cx.listener(move |_probe, action: &ClosePanel, _window, _cx| {
                    if let PaneTarget::Panel(id) = action.0 {
                        seen_close.set(Some((CLOSE, id)));
                    }
                }),
            )
            .on_action(
                cx.listener(move |_probe, action: &FloatPanel, _window, _cx| {
                    if let PaneTarget::Panel(id) = action.0 {
                        seen_float.set(Some((FLOAT, id)));
                    }
                }),
            )
            .child(suffix)
    }
}

/// Click the named button on a docked or floating title bar, and assert the
/// action that reaches the workspace.
///
/// The buttons dispatch through the *window*, not the context: `cx` reaches
/// the active window with `WindowHandle::update`, which is refused while the
/// click that would make the call is still being dispatched — the failure
/// logs a bare `window not found` and nothing happens. A simulated click on
/// the real button is what covers that, and the assertion on the id covers
/// the action arriving for the right pane.
fn clicking_a_title_button_dispatches(
    cx: &mut TestAppContext,
    selector: &'static str,
    docked: bool,
    expected: &'static str,
) {
    let seen = std::rc::Rc::new(std::cell::Cell::new(None));
    // The `+` button is gpui-component chrome and reads that crate's
    // globals while it lays itself out, so a test app has to install them
    // the way the app does at startup or the draw panics.
    init_kit(cx);
    let (view, cx) = cx.add_window_view({
        let seen = seen.clone();
        move |window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let label = cx.entity_id();
            Probe {
                seen,
                focus,
                docked,
                label,
            }
        }
    });
    cx.run_until_parked();

    let button = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("the pane drew its {selector} button"));
    cx.simulate_mouse_down(button.center(), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(button.center(), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();

    assert_eq!(
        seen.get(),
        Some((expected, view.entity_id())),
        "{selector} must ask the workspace to {expected} the pane it was drawn on"
    );
}

/// A docked pane's float button asks to float it.
#[gpui::test]
fn clicking_float_asks_to_float_the_pane(cx: &mut TestAppContext) {
    clicking_a_title_button_dispatches(cx, "title-float", true, FLOAT);
}

/// A floating pane's × asks to close it.
#[gpui::test]
fn clicking_close_asks_to_close_the_pane(cx: &mut TestAppContext) {
    clicking_a_title_button_dispatches(cx, "title-close", false, CLOSE);
}

/// A floating pane has no dock button: it goes back by being dragged, so
/// its title bar carries only the ×.
#[gpui::test]
fn a_floating_pane_offers_only_close(cx: &mut TestAppContext) {
    init_kit(cx);
    let (_view, cx) = cx.add_window_view(|window, cx| {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let label = cx.entity_id();
        Probe {
            seen: std::rc::Rc::new(std::cell::Cell::new(None)),
            focus,
            docked: false,
            label,
        }
    });
    cx.run_until_parked();

    assert!(
        cx.debug_bounds("title-close").is_some(),
        "a floating pane can still be closed"
    );
    assert!(
        cx.debug_bounds("title-float").is_none(),
        "and has no button to dock it back — that is the drag's job"
    );
}
