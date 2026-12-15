//! The modal asking about a taken name: the new name to give, offered
//! from `new-name` and changeable; or the one there to the trash, to take
//! its place; or this one left out; with, while more are taken, doing the
//! same for the rest. Enter in the field gives the name; Escape, Cancel or
//! a click outside cancels the whole operation.

use gpui::prelude::*;
use gpui::{Context, Entity, EventEmitter, SharedString, Window, div, px};
use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};

use super::super::modal::{self, Answered, Modal};
use super::Clashes;

/// A taken name, as the modal shows it.
#[derive(Clone, Debug)]
pub struct Clash {
    /// The name taken.
    pub name: String,
    /// The folder it is taken in, for a person to read.
    pub folder: String,
    /// The new name offered.
    pub offered: String,
    /// Whether the one there can go to the trash to make room.
    pub can_replace: bool,
    /// How many more are taken, after this one.
    pub more: usize,
}

/// What is chosen for a taken name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Give it this name.
    Rename(String),
    /// Put the one there in the trash, and take its place.
    Replace,
    /// Leave it out.
    Skip,
}

pub struct NameTakenDialog {
    clashes: Clashes,
    /// The one asked about, of those.
    clash: Clash,
    name: Entity<InputState>,
    for_rest: bool,
    problem: Option<SharedString>,
    _subscription: gpui::Subscription,
}

impl EventEmitter<Answered<Clashes>> for NameTakenDialog {}

impl Modal for NameTakenDialog {
    /// The names, all settled.
    type Answer = Clashes;

    /// Give the name in the field.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        self.answer(Answer::Rename(name), window, cx);
    }
}

impl NameTakenDialog {
    /// Ask about each of `clashes` in turn, of which there is one at least.
    pub fn new(clashes: Clashes, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let clash = clashes.first(cx).expect("a name is taken");
        let name = cx.new(|cx| InputState::new(window, cx).default_value(clash.offered.clone()));
        let subscription = modal::on_enter(&name, window, cx);
        name.update(cx, |name, cx| name.focus(window, cx));
        Self {
            clashes,
            clash,
            name,
            for_rest: false,
            problem: None,
            _subscription: subscription,
        }
    }

    /// Ask about the next taken name, as it is now.
    fn show(&mut self, clash: Clash, window: &mut Window, cx: &mut Context<Self>) {
        let offered = clash.offered.clone();
        self.clash = clash;
        self.problem = None;
        self.name.update(cx, |name, cx| {
            name.set_value(offered, window, cx);
            name.focus(window, cx);
        });
        cx.notify();
    }

    pub fn set_for_rest(&mut self, for_rest: bool, cx: &mut Context<Self>) {
        self.for_rest = for_rest;
        cx.notify();
    }

    /// Settle the name asked about, and go on to the next taken; or say what
    /// is wrong with the answer.
    pub fn answer(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        if answer == Answer::Replace && !self.clash.can_replace {
            return;
        }
        if let Err(problem) = self.clashes.settle(&answer, self.for_rest, cx) {
            self.problem = Some(problem.into());
            return cx.notify();
        }
        match self.clashes.first(cx) {
            Some(next) => self.show(next, window, cx),
            None => self.answered(self.clashes.clone(), cx),
        }
    }

    /// Set the field, as typing would.
    #[cfg(feature = "testing")]
    pub fn type_name(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name
            .update(cx, |name, cx| name.set_value(text.to_string(), window, cx));
    }

    /// The name in the field.
    #[cfg(feature = "testing")]
    pub fn name_value(&self, cx: &gpui::App) -> String {
        self.name.read(cx).value().to_string()
    }

    /// The name asked about.
    #[cfg(feature = "testing")]
    pub fn asked_about(&self) -> &str {
        &self.clash.name
    }

    #[cfg(feature = "testing")]
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }
}

impl Render for NameTakenDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &crate::settings::get(cx).theme;
        let muted = |text: SharedString| modal::muted(text, theme);
        let clash = &self.clash;
        let title: SharedString = format!("{} is already in {}", clash.name, clash.folder).into();
        let replace_about: SharedString = if clash.can_replace {
            format!("Replace puts the {} there in the trash.", clash.name).into()
        } else {
            "What is there cannot be replaced: it is what is being worked on, or it has no trash to go to.".into()
        };

        modal::card("name-taken-dialog", 480.0, title, cx)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(modal::label("Give it the name", theme))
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
            .children(
                self.problem
                    .clone()
                    .map(|problem| modal::problem(problem, theme)),
            )
            .child(
                modal::buttons()
                    .child(
                        Button::new("name-taken-cancel")
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(Button::new("name-taken-skip").label("Skip").on_click(
                        cx.listener(|this, _, window, cx| this.answer(Answer::Skip, window, cx)),
                    ))
                    .child(
                        Button::new("name-taken-replace")
                            .label("Replace")
                            .disabled(!clash.can_replace)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.answer(Answer::Replace, window, cx)
                            })),
                    )
                    .child(
                        Button::new("name-taken-rename")
                            .primary()
                            .label("Rename")
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
    }
}
