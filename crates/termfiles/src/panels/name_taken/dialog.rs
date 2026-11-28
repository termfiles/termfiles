//! The modal asking about a taken name: the new name to give, offered
//! from `new-name` and changeable; or the one there to the trash, to take
//! its place; or this one left out; with, while more are taken, doing the
//! same for the rest. Enter in the field gives the name; Escape, Cancel or
//! a click outside cancels the whole operation.

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    SharedString, Window, div, px, rgb,
};
use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::settings::Settings;

/// A taken name, as the modal shows it.
#[derive(Clone, Debug)]
pub(super) struct Clash {
    /// The name taken.
    pub(super) name: String,
    /// The folder it is taken in, for a person to read.
    pub(super) folder: String,
    /// The new name offered.
    pub(super) offered: String,
    /// Whether the one there can go to the trash to make room.
    pub(super) can_replace: bool,
    /// How many more are taken, after this one.
    pub(super) more: usize,
}

/// What is chosen for a taken name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::panels) enum Answer {
    /// Give it this name.
    Rename(String),
    /// Put the one there in the trash, and take its place.
    Replace,
    /// Leave it out.
    Skip,
    /// Do none of the operation.
    Cancel,
}

pub(super) enum DialogEvent {
    /// The answer, and whether it goes for the rest too.
    Answered(Answer, bool),
}

pub(in crate::panels) struct NameTakenDialog {
    clash: Clash,
    name: Entity<InputState>,
    for_rest: bool,
    problem: Option<SharedString>,
    /// What had the keyboard before, to give it back.
    target: Option<FocusHandle>,
    _subscription: gpui::Subscription,
}

impl EventEmitter<DialogEvent> for NameTakenDialog {}

impl NameTakenDialog {
    pub(super) fn new(clash: Clash, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let target = window.focused(cx);
        let name = cx.new(|cx| InputState::new(window, cx).default_value(clash.offered.clone()));
        let subscription = cx.subscribe_in(&name, window, Self::on_input);
        name.update(cx, |name, cx| name.focus(window, cx));
        Self {
            clash,
            name,
            for_rest: false,
            problem: None,
            target,
            _subscription: subscription,
        }
    }

    /// Ask about the next taken name, as it is now.
    pub(super) fn show(&mut self, clash: Clash, window: &mut Window, cx: &mut Context<Self>) {
        let offered = clash.offered.clone();
        self.clash = clash;
        self.problem = None;
        self.name.update(cx, |name, cx| {
            name.set_value(offered, window, cx);
            name.focus(window, cx);
        });
        cx.notify();
    }

    fn on_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let InputEvent::PressEnter { .. } = event {
            self.rename(cx);
        }
    }

    /// Give the keyboard back to what had it before the modal opened.
    pub(super) fn restore_focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(target) = &self.target {
            target.focus(window, cx);
        }
    }

    pub(super) fn set_problem(&mut self, problem: String, cx: &mut Context<Self>) {
        self.problem = Some(problem.into());
        cx.notify();
    }

    pub(in crate::panels) fn set_for_rest(&mut self, for_rest: bool, cx: &mut Context<Self>) {
        self.for_rest = for_rest;
        cx.notify();
    }

    /// Give the name in the field.
    pub(in crate::panels) fn rename(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        self.answer(Answer::Rename(name), cx);
    }

    pub(in crate::panels) fn answer(&mut self, answer: Answer, cx: &mut Context<Self>) {
        if answer == Answer::Replace && !self.clash.can_replace {
            return;
        }
        let for_rest = self.for_rest && self.clash.more > 0;
        cx.emit(DialogEvent::Answered(answer, for_rest));
    }

    /// Set the field, as typing would.
    #[cfg(test)]
    pub(in crate::panels) fn type_name(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.name
            .update(cx, |name, cx| name.set_value(text.to_string(), window, cx));
    }

    /// The name in the field.
    #[cfg(test)]
    pub(in crate::panels) fn name_value(&self, cx: &App) -> String {
        self.name.read(cx).value().to_string()
    }

    /// The name asked about.
    #[cfg(test)]
    pub(in crate::panels) fn asked_about(&self) -> &str {
        &self.clash.name
    }

    #[cfg(test)]
    pub(in crate::panels) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }
}

impl Render for NameTakenDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &Settings::get(cx).theme;
        let muted = |text: SharedString| {
            div()
                .text_xs()
                .text_color(rgb(theme.files_text_muted))
                .child(text)
        };
        let row = || div().flex().flex_row().gap(px(6.0)).items_center();
        let clash = &self.clash;
        let title: SharedString = format!("{} is already in {}", clash.name, clash.folder).into();
        let replace_about: SharedString = if clash.can_replace {
            format!("Replace puts the {} there in the trash.", clash.name).into()
        } else {
            "What is there cannot be replaced: it is what is being worked on, or it has no trash to go to.".into()
        };

        div()
            .id("name-taken-dialog")
            .w(px(480.0))
            .p(px(16.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(theme.pane_border))
            .bg(rgb(theme.pane_background))
            .text_color(rgb(theme.foreground))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.answer(Answer::Cancel, cx);
                }
            }))
            .child(div().text_base().child(title))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme.title_text))
                            .child("Give it the name"),
                    )
                    .child(Input::new(&self.name)),
            )
            .child(muted(replace_about))
            .when(clash.more > 0, |dialog| {
                let label = match clash.more {
                    1 => "Do the same for the 1 more taken".to_string(),
                    more => format!("Do the same for the {more} more taken"),
                };
                dialog.child(
                    Checkbox::new("name-taken-rest")
                        .label(label)
                        .checked(self.for_rest)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_for_rest(*checked, cx)
                        })),
                )
            })
            .children(self.problem.clone().map(|problem| {
                div()
                    .text_sm()
                    .text_color(rgb(theme.files_error))
                    .child(problem)
            }))
            .child(
                row()
                    .justify_end()
                    .child(
                        Button::new("name-taken-cancel").label("Cancel").on_click(
                            cx.listener(|this, _, _, cx| this.answer(Answer::Cancel, cx)),
                        ),
                    )
                    .child(
                        Button::new("name-taken-skip")
                            .label("Skip")
                            .on_click(cx.listener(|this, _, _, cx| this.answer(Answer::Skip, cx))),
                    )
                    .child(
                        Button::new("name-taken-replace")
                            .label("Replace")
                            .disabled(!clash.can_replace)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.answer(Answer::Replace, cx)),
                            ),
                    )
                    .child(
                        Button::new("name-taken-rename")
                            .primary()
                            .label("Rename")
                            .on_click(cx.listener(|this, _, _, cx| this.rename(cx))),
                    ),
            )
            // A click inside is the modal's, not the backdrop's.
            .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, _, cx| {
                cx.stop_propagation()
            })
    }
}
