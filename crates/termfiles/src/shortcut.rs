//! A key binding as the UI shows it, every keystroke of it.
//!
//! gpui-component 0.7.3 shows an action's binding by its first keystroke
//! alone (`Kbd::binding_for_action_in`, which its menus draw their hints
//! with), so a sequence such as vim's `, n` shows as `,`, and every sort
//! looks bound to the same key. [`Shortcut`] keeps the whole sequence and
//! draws each keystroke, and [`menu_item_with_check`] puts it in a menu.

use gpui::prelude::*;
use gpui::{
    Action, App, AsKeystroke as _, FocusHandle, KeyBinding, Keystroke, SharedString, Window, div,
    transparent_white,
};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::menu::PopupMenu;

/// The keystrokes an action is bound to, to draw.
#[derive(Clone, IntoElement)]
pub struct Shortcut {
    keys: Vec<Keystroke>,
    /// Drawn as a menu draws its hints: bare text, not boxed keys.
    plain: bool,
}

impl Shortcut {
    /// The binding that runs `action` from `focus` now, if one does.
    pub fn for_action_in(
        action: &dyn Action,
        focus: &FocusHandle,
        window: &Window,
    ) -> Option<Self> {
        let binding = window.highest_precedence_binding_for_action_in(action, focus)?;
        let keys: Vec<Keystroke> = binding
            .keystrokes()
            .iter()
            .map(|key| key.as_keystroke().clone())
            .collect();
        (!keys.is_empty()).then_some(Self { keys, plain: false })
    }

    /// Drawn as a menu draws its hints.
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }
}

/// The keys that run `action` from where the keyboard is now, as text
/// ("Ctrl+Enter", a sequence's keystrokes apart: ", n"), for a line that
/// names them; `None` when none do.
pub fn text_for_action(action: &dyn Action, window: &Window) -> Option<String> {
    keys_text(&window.highest_precedence_binding_for_action(action)?)
}

/// The keys that run `action` from `focus`, as [`text_for_action`] gives
/// them: for what has the keyboard only while it is used, as a search
/// field, named while something else has it.
pub fn text_for_action_in(
    action: &dyn Action,
    focus: &FocusHandle,
    window: &Window,
) -> Option<String> {
    keys_text(&window.highest_precedence_binding_for_action_in(action, focus)?)
}

fn keys_text(binding: &KeyBinding) -> Option<String> {
    let keys: Vec<String> = binding
        .keystrokes()
        .iter()
        .map(|key| Kbd::format(key.as_keystroke()))
        .collect();
    (!keys.is_empty()).then(|| keys.join(" "))
}

/// `name`, then `keys` in brackets, if there are any: "Add (Shift+Enter)",
/// or "Add" once nothing is bound to it.
pub fn named_with(name: &str, keys: Option<String>) -> String {
    match keys {
        Some(keys) => format!("{name} ({keys})"),
        None => name.to_string(),
    }
}

/// `name`, then the keys that run `action` in brackets: see [`named_with`].
pub fn named_with_keys(name: &str, action: &dyn Action, window: &Window) -> String {
    named_with(name, text_for_action(action, window))
}

impl RenderOnce for Shortcut {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let plain = self.plain;
        div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap_1()
            .children(self.keys.into_iter().map(move |key| {
                let kbd = Kbd::new(key);
                if plain {
                    // As the menu styles the hint it draws itself.
                    kbd.p_0().flex_nowrap().border_0().bg(transparent_white())
                } else {
                    kbd
                }
            }))
    }
}

/// A menu item with a check, as `PopupMenu::menu_with_check` makes, but
/// with the whole of its action's binding from `focus` as its hint.
pub fn menu_item_with_check(
    menu: PopupMenu,
    label: impl Into<SharedString>,
    checked: bool,
    action: Box<dyn Action>,
    focus: FocusHandle,
) -> PopupMenu {
    let label = label.into();
    let bound = action.boxed_clone();
    menu.menu_element_with_check(checked, action, move |window, _cx| {
        div()
            .flex()
            .flex_row()
            .w_full()
            .gap_3()
            .items_center()
            .justify_between()
            .child(label.clone())
            .children(Shortcut::for_action_in(bound.as_ref(), &focus, window).map(Shortcut::plain))
    })
}
