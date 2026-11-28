//! The Compress modal: the archive's name, its format as a row of buttons,
//! how hard to compress, a password (for a zip), splitting into parts, and
//! smart contents. Enter in a field, or the Compress button, makes it;
//! Escape, Cancel or a click outside closes it.

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EntityId, EventEmitter, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, SharedString, Window, div, px, rgb,
};
use gpui_kit::base::{Disableable as _, Selectable as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::settings::Settings;

use super::{FORMATS, Level, Request, contents, offered_name};

/// What the modal ends with.
pub(in crate::panels) enum DialogEvent {
    Compress(Request),
    Cancel,
}

/// The modal's state.
pub(in crate::panels) struct CompressDialog {
    panel: EntityId,
    paths: Vec<PathBuf>,
    /// The format picked, a place in [`FORMATS`].
    format: usize,
    level: Level,
    smart: bool,
    split: bool,
    name: Entity<InputState>,
    password: Entity<InputState>,
    part_size: Entity<InputState>,
    /// What is wrong with what is filled in, after a try.
    problem: Option<SharedString>,
    /// What had the keyboard before, to give it back.
    target: Option<FocusHandle>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl EventEmitter<DialogEvent> for CompressDialog {}

impl CompressDialog {
    pub(in crate::panels) fn new(
        panel: EntityId,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let target = window.focused(cx);
        let offered = offered_name(&paths);
        let name = cx.new(|cx| InputState::new(window, cx).default_value(offered));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("No password")
        });
        let part_size = cx.new(|cx| InputState::new(window, cx).default_value("100"));
        let mut subscriptions = Vec::new();
        for input in [&name, &password, &part_size] {
            subscriptions.push(cx.subscribe_in(input, window, Self::on_input));
        }
        name.update(cx, |name, cx| name.focus(window, cx));
        Self {
            panel,
            paths,
            format: 0,
            level: Level::default(),
            smart: true,
            split: false,
            name,
            password,
            part_size,
            problem: None,
            target,
            _subscriptions: subscriptions,
        }
    }

    fn on_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let InputEvent::PressEnter { .. } = event {
            self.submit(window, cx);
        }
    }

    /// Give the keyboard back to what had it before the modal opened.
    pub(in crate::panels) fn restore_focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(target) = &self.target {
            target.focus(window, cx);
        }
    }

    pub(in crate::panels) fn pick_format(&mut self, format: usize, cx: &mut Context<Self>) {
        if format < FORMATS.len() {
            self.format = format;
            cx.notify();
        }
    }

    pub(in crate::panels) fn pick_level(&mut self, level: Level, cx: &mut Context<Self>) {
        self.level = level;
        cx.notify();
    }

    /// Turn smart contents on or off: what goes in, not what it is called.
    pub(in crate::panels) fn set_smart(&mut self, smart: bool, cx: &mut Context<Self>) {
        self.smart = smart;
        cx.notify();
    }

    pub(in crate::panels) fn set_split(&mut self, split: bool, cx: &mut Context<Self>) {
        self.split = split;
        cx.notify();
    }

    /// Set a field, as typing would: `"name"`, `"password"` or `"part-size"`.
    #[cfg(test)]
    pub(in crate::panels) fn type_into(
        &mut self,
        field: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = match field {
            "name" => &self.name,
            "password" => &self.password,
            _ => &self.part_size,
        };
        input.update(cx, |input, cx| {
            input.set_value(text.to_string(), window, cx)
        });
    }

    /// The name in the field.
    #[cfg(test)]
    pub(in crate::panels) fn name_value(&self, cx: &App) -> String {
        self.name.read(cx).value().to_string()
    }

    /// What is wrong with the form, after a try.
    #[cfg(test)]
    pub(in crate::panels) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// The archive the form asks for, or what is wrong with it.
    fn request(&self, cx: &App) -> Result<Request, String> {
        let format = &FORMATS[self.format];
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() || name.contains('/') {
            return Err("the name is one name, with no / in it".into());
        }
        let (base, names) =
            contents(&self.paths, self.smart).ok_or("there is nothing to put in")?;
        if names.is_empty() {
            return Err("the folder is empty: there is nothing to put in".into());
        }
        let into = self
            .paths
            .first()
            .and_then(|path| path.parent())
            .map(PathBuf::from)
            .ok_or("there is nowhere to put it")?;
        let password = self.password.read(cx).value().to_string();
        let part_size = if self.split {
            let text = self.part_size.read(cx).value();
            let megabytes: f64 = text
                .trim()
                .parse()
                .ok()
                .filter(|size: &f64| *size > 0.0)
                .ok_or("a part's size is a number of MB above zero")?;
            Some(((megabytes * 1024.0 * 1024.0) as u64).max(1))
        } else {
            None
        };
        Ok(Request {
            panel: self.panel,
            base,
            names,
            into,
            file: format!("{name}{}", format.ending),
            level: self.level,
            password: (format.takes_password && !password.is_empty()).then_some(password),
            part_size,
        })
    }

    /// Make the archive, if the form is right; else say what is wrong.
    pub(in crate::panels) fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        match self.request(cx) {
            Ok(request) => cx.emit(DialogEvent::Compress(request)),
            Err(problem) => {
                self.problem = Some(problem.into());
                cx.notify();
            }
        }
    }

    pub(in crate::panels) fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(DialogEvent::Cancel);
    }
}

impl Render for CompressDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &Settings::get(cx).theme;
        let format = &FORMATS[self.format];
        let label = |text: &'static str| {
            div()
                .text_sm()
                .text_color(rgb(theme.title_text))
                .child(text)
        };
        let muted = |text: SharedString| {
            div()
                .text_xs()
                .text_color(rgb(theme.files_text_muted))
                .child(text)
        };
        let row = || div().flex().flex_row().gap(px(6.0)).items_center();

        let formats = FORMATS
            .iter()
            .enumerate()
            .fold(row(), |buttons, (ix, each)| {
                buttons.child(
                    Button::new(("compress-format", ix))
                        .label(each.label)
                        .selected(ix == self.format)
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_format(ix, cx))),
                )
            });
        let levels = Level::ALL.iter().copied().fold(row(), |buttons, level| {
            buttons.child(
                Button::new(("compress-level", level as usize))
                    .label(level.label())
                    .selected(level == self.level)
                    .disabled(!format.compresses)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_level(level, cx))),
            )
        });
        let smart_about: SharedString = if self.smart {
            "A single folder goes in as its contents; anything else as it is.".into()
        } else {
            "Everything picked, as it is.".into()
        };

        div()
            .id("compress-dialog")
            .w(px(520.0))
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
                    this.cancel(cx);
                }
            }))
            .child(div().text_base().child("Compress"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(label("Name"))
                    .child(
                        row()
                            .child(div().flex_1().child(Input::new(&self.name)))
                            .child(muted(format.ending.into())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(label("Format"))
                    .child(formats)
                    .child(muted(format.about.into())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(label("Compression"))
                    .child(levels),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        Checkbox::new("compress-smart")
                            .label("Smart contents")
                            .checked(self.smart)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.set_smart(*checked, cx)
                            })),
                    )
                    .child(muted(smart_about)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(label("Password"))
                    .child(Input::new(&self.password).disabled(!format.takes_password))
                    .child(muted(if format.takes_password {
                        "Encrypted with AES-256.".into()
                    } else {
                        "Only a zip can have a password.".into()
                    })),
            )
            .child(
                row()
                    .child(
                        Checkbox::new("compress-split")
                            .label("Split into parts of")
                            .checked(self.split)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.set_split(*checked, cx)
                            })),
                    )
                    .child(
                        div()
                            .w(px(80.0))
                            .child(Input::new(&self.part_size).disabled(!self.split)),
                    )
                    .child(muted("MB".into())),
            )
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
                        Button::new("compress-cancel")
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(
                        Button::new("compress-go")
                            .primary()
                            .label("Compress")
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
            // A click inside is the modal's, not the backdrop's.
            .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, _, cx| {
                cx.stop_propagation()
            })
    }
}
