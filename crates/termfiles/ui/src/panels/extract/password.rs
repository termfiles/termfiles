//! The modal asking an archive's password, to extract it: a field that
//! shows dots, saying when the last one tried was wrong. Enter or Extract
//! gives it; Escape, Cancel or a click outside gives up.

use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, SharedString, Window};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};

use super::super::modal::{self, Answered, Modal};

pub struct PasswordDialog {
    /// The archive's name.
    name: String,
    /// Whether the last password tried was wrong.
    wrong: bool,
    password: Entity<InputState>,
    _subscription: gpui::Subscription,
}

impl EventEmitter<Answered<String>> for PasswordDialog {}

impl Modal for PasswordDialog {
    type Answer = String;

    /// Give the password typed. An empty one is no password to try.
    fn submit(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let password = self.password.read(cx).value().to_string();
        if !password.is_empty() {
            self.answered(password, cx);
        }
    }
}

impl PasswordDialog {
    pub fn new(name: String, wrong: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let subscription = modal::on_enter(&password, window, cx);
        password.update(cx, |password, cx| password.focus(window, cx));
        Self {
            name,
            wrong,
            password,
            _subscription: subscription,
        }
    }

    /// Set the field, as typing would.
    #[cfg(feature = "testing")]
    pub fn type_password(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.password.update(cx, |password, cx| {
            password.set_value(text.to_string(), window, cx)
        });
    }

    /// Whether it says the last password was wrong.
    #[cfg(feature = "testing")]
    pub fn says_wrong(&self) -> bool {
        self.wrong
    }
}

impl Render for PasswordDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &crate::settings::get(cx).theme;
        let title: SharedString = format!("{} has a password", self.name).into();
        modal::card("password-dialog", 420.0, title, cx)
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
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}
