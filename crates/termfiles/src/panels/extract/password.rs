//! The modal asking an archive's password, to extract it: a field that
//! shows dots, saying when the last one tried was wrong. Enter or Extract
//! gives it; Escape, Cancel or a click outside gives up.

use gpui::prelude::*;
use gpui::{App, Context, Entity, EventEmitter, FocusHandle, SharedString, Window};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::settings::Settings;

use super::super::modal;

/// What the modal ends with: the password typed, or `None` to give up.
pub(in crate::panels) struct Answered(pub(in crate::panels) Option<String>);

pub(in crate::panels) struct PasswordDialog {
    /// The archive's name.
    name: String,
    /// Whether the last password tried was wrong.
    wrong: bool,
    password: Entity<InputState>,
    /// What had the keyboard before, to give it back.
    target: Option<FocusHandle>,
    _subscription: gpui::Subscription,
}

impl EventEmitter<Answered> for PasswordDialog {}

impl PasswordDialog {
    pub(super) fn new(
        name: String,
        wrong: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let target = window.focused(cx);
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let subscription = cx.subscribe_in(&password, window, Self::on_input);
        password.update(cx, |password, cx| password.focus(window, cx));
        Self {
            name,
            wrong,
            password,
            target,
            _subscription: subscription,
        }
    }

    fn on_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let InputEvent::PressEnter { .. } = event {
            self.submit(cx);
        }
    }

    /// Give the keyboard back to what had it before the modal opened.
    pub(super) fn restore_focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(target) = &self.target {
            target.focus(window, cx);
        }
    }

    /// Give the password typed. An empty one is no password to try.
    pub(in crate::panels) fn submit(&mut self, cx: &mut Context<Self>) {
        let password = self.password.read(cx).value().to_string();
        if !password.is_empty() {
            cx.emit(Answered(Some(password)));
        }
    }

    pub(in crate::panels) fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(Answered(None));
    }

    /// Set the field, as typing would.
    #[cfg(test)]
    pub(in crate::panels) fn type_password(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.password.update(cx, |password, cx| {
            password.set_value(text.to_string(), window, cx)
        });
    }

    /// Whether it says the last password was wrong.
    #[cfg(test)]
    pub(in crate::panels) fn says_wrong(&self) -> bool {
        self.wrong
    }
}

impl Render for PasswordDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &Settings::get(cx).theme;
        let title: SharedString = format!("{} has a password", self.name).into();
        modal::card(
            "password-dialog",
            420.0,
            title,
            |this, cx| this.cancel(cx),
            cx,
        )
        .child(Input::new(&self.password))
        .when(self.wrong, |dialog| {
            dialog.child(modal::problem("That password is wrong: try again.", theme))
        })
        .child(
            modal::buttons()
                .child(
                    Button::new("password-cancel")
                        .label("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                )
                .child(
                    Button::new("password-extract")
                        .primary()
                        .label("Extract")
                        .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                ),
        )
    }
}
