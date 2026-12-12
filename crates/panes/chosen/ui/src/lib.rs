//! A pane listing what has been added to be chosen, while termfiles is a
//! file chooser of many: each with Remove, and Clear for them all. A click
//! on one asks to show it. Outside a pick of many it says there is nothing
//! to choose.

use std::path::Path;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, IntoElement, Render, SharedString, Window, div, px, rgb};
use termfiles_chosen_protocol::{Command, State};
use termfiles_files_ui::home_relative;

/// Hands a command to whoever keeps what was added.
pub type SendCommand = Rc<dyn Fn(Command, &mut Window, &mut App)>;

/// The colors a chosen pane is drawn in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChosenStyle {
    pub background: u32,
    pub text: u32,
    pub muted: u32,
    pub hover: u32,
}

pub struct ChosenPane {
    state: State,
    send: SendCommand,
    style: ChosenStyle,
    /// How the Add is reached, for saying so while nothing is added.
    add: String,
}

impl ChosenPane {
    pub fn new(send: SendCommand) -> Self {
        Self {
            state: State::default(),
            send,
            style: ChosenStyle::default(),
            add: "Add".into(),
        }
    }

    /// What it shows.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Show what `state` has.
    pub fn show(&mut self, state: State, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.notify();
        }
    }

    /// Draw in `style`, saying `add` reaches the Add, from now on. Set
    /// while its holder draws, so this asks for no drawing of its own.
    pub fn set_look(&mut self, style: ChosenStyle, add: String) {
        self.style = style;
        self.add = add;
    }

    fn send(&self, command: Command, window: &mut Window, cx: &mut App) {
        (self.send)(command, window, cx);
    }
}

impl Render for ChosenPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ChosenStyle {
            background,
            text,
            muted,
            ..
        } = self.style;
        let said = |what: String| {
            div()
                .p(px(8.0))
                .text_color(rgb(muted))
                .child(what)
                .into_any_element()
        };
        let body = match self.state.added.clone() {
            None => said(
                "Nothing is being chosen: this lists what `termfiles pick --multiple` adds".into(),
            ),
            Some(added) if added.is_empty() => said(format!(
                "Nothing added yet: {} puts the selection here",
                self.add
            )),
            Some(added) => div()
                .flex()
                .flex_col()
                .child(self.header(added.len(), cx))
                .children(
                    added
                        .iter()
                        .enumerate()
                        .map(|(ix, path)| self.row(ix, path, cx)),
                )
                .into_any_element(),
        };
        div()
            .id("chosen")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(background))
            .text_color(rgb(text))
            .text_sm()
            .child(body)
    }
}

impl ChosenPane {
    /// How many were added, and Clear.
    fn header(&self, count: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ChosenStyle { muted, hover, .. } = self.style;
        let said = match count {
            1 => "1 added".to_string(),
            count => format!("{count} added"),
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.0))
            .py(px(2.0))
            .text_color(rgb(muted))
            .child(div().flex_1().child(said))
            .child(
                control("chosen-clear", "Clear", muted, hover).on_click(
                    cx.listener(|pane, _, window, cx| pane.send(Command::Clear, window, cx)),
                ),
            )
    }

    /// One added: its name and folder, shown in the file pane by a click,
    /// and its Remove.
    fn row(&self, ix: usize, path: &Path, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ChosenStyle { muted, hover, .. } = self.style;
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let folder = path.parent().map(home_relative).unwrap_or_default();
        let (shown, removed) = (path.to_path_buf(), path.to_path_buf());
        div()
            .id(SharedString::from(format!("chosen-{ix}")))
            .debug_selector(move || format!("chosen-{ix}"))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(2.0))
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(hover)))
            .on_click(cx.listener(move |pane, _, window, cx| {
                pane.send(Command::Show(shown.clone()), window, cx);
            }))
            .child(div().flex_none().child(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(muted))
                    .child(folder),
            )
            .child(
                control(
                    SharedString::from(format!("chosen-remove-{ix}")),
                    "Remove",
                    muted,
                    hover,
                )
                .debug_selector(move || format!("chosen-remove-{ix}"))
                .on_click(cx.listener(move |pane, _, window, cx| {
                    // Not the row's click, which shows it.
                    cx.stop_propagation();
                    pane.send(Command::Remove(removed.clone()), window, cx);
                })),
            )
    }
}

/// A small text button.
fn control(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    muted: u32,
    hover: u32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(6.0))
        .rounded(px(4.0))
        .text_color(rgb(muted))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(hover)))
        .child(label)
}
