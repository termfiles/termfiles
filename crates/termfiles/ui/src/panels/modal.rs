//! A modal over the window: a dialog drawn over everything else, near the
//! top, on a backdrop that takes the pointer from what is under it and
//! cancels the dialog when clicked, as the palette's does. The Compress
//! modal ([`super::compress`]), the taken-name one ([`super::name_taken`])
//! and the password one ([`super::extract`]) are drawn this way.
//!
//! One is opened with [`Workspace::ask_in_modal`], given what makes it and
//! what to do once it is answered; a new one needs its own [`Modal`] and that
//! call, and nothing in the window. The window has one open at a time:
//! another asked for meanwhile waits for it to close ([`Modals`]), so that
//! no question is lost. Enter in a field ([`on_enter`]) submits, Escape and a
//! click outside cancel, and focus goes back to what had it.
//!
//! Each dialog is drawn on a [`card`], with its parts in the same look:
//! [`label`]s over its fields, [`muted`] notes, what is wrong as a
//! [`problem`], and its [`buttons`] at the bottom right.

use std::collections::VecDeque;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, Context, Div, Entity, EventEmitter, FocusHandle, KeyDownEvent,
    MouseButton, MouseDownEvent, Render, SharedString, Stateful, Subscription, Window, div, px,
    rgb,
};
use gpui_kit::component::input::{InputEvent, InputState};

use crate::settings::Theme;

use super::workspace::Workspace;

/// What a modal ends with: its answer, or `None` when it was cancelled.
pub struct Answered<A>(pub Option<A>);

/// A dialog to open with [`Workspace::ask_in_modal`].
pub trait Modal: Render + EventEmitter<Answered<Self::Answer>> {
    type Answer: Clone + 'static;

    /// How far down the window it is.
    const TOP: f32 = 96.0;

    /// Answer with what is filled in, or say what is wrong with it: Enter
    /// in a field, or its main button.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>);

    /// Close with `answer`.
    fn answered(&mut self, answer: Self::Answer, cx: &mut Context<Self>) {
        cx.emit(Answered(Some(answer)));
    }

    /// Close with no answer.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(Answered(None));
    }
}

/// The modal open over the window, and what waits for it to close.
#[derive(Default)]
pub struct Modals {
    open: Option<Open>,
    waiting: VecDeque<Waiting>,
}

struct Open {
    view: AnyView,
    /// Draws it, over its backdrop.
    draw: Box<dyn Fn() -> AnyElement>,
    /// What had focus before, to give it back.
    target: Option<FocusHandle>,
    _answered: Subscription,
}

type Waiting = Box<dyn FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

impl Modals {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The modal open, if it is a `M`.
    pub fn open_as<M: Modal>(&self) -> Option<Entity<M>> {
        self.open.as_ref()?.view.clone().downcast().ok()
    }
}

impl Workspace {
    /// Open the modal `make` makes, and do `then` with its answer once it is
    /// closed, `None` when it was cancelled. While another is open, it is
    /// made and opened only once that one has closed.
    pub fn ask_in_modal<M: Modal>(
        &mut self,
        make: impl FnOnce(&mut Window, &mut Context<M>) -> M + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Option<M::Answer>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.modals.is_open() {
            return self.after_modal(move |this, window, cx| {
                this.ask_in_modal(make, window, cx, then);
            });
        }
        let target = window.focused(cx);
        let modal = cx.new(|cx| make(window, cx));
        let mut then = Some(then);
        let answered = cx.subscribe_in(&modal, window, {
            move |this, _, Answered(answer): &Answered<M::Answer>, window, cx| {
                // Once, however often it is answered before it is gone.
                let Some(then) = then.take() else {
                    return;
                };
                this.close_modal(window, cx);
                then(this, answer.clone(), window, cx);
                this.open_waiting(window, cx);
            }
        });
        self.modals.open = Some(Open {
            view: modal.clone().into(),
            draw: Box::new(move || over_window(modal.clone()).into_any_element()),
            target,
            _answered: answered,
        });
        cx.notify();
    }

    /// Do `what` once the modal open has closed, after what is waiting
    /// already.
    pub fn after_modal(
        &mut self,
        what: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.modals.waiting.push_back(Box::new(what));
    }

    fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(target) = self.modals.open.take().and_then(|open| open.target) {
            target.focus(window, cx);
        }
        cx.notify();
    }

    /// Go on with what waits for the modal to close, until one is open
    /// again.
    fn open_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while !self.modals.is_open()
            && let Some(next) = self.modals.waiting.pop_front()
        {
            next(self, window, cx);
        }
        if !self.is_asking() {
            self.after_asking(window, cx);
        }
    }

    /// The modal open, over its backdrop.
    pub fn render_modal(&self) -> Option<AnyElement> {
        self.modals.open.as_ref().map(|open| (open.draw)())
    }
}

/// `modal`, over a backdrop whose click cancels it.
fn over_window<M: Modal>(modal: Entity<M>) -> impl IntoElement {
    let backdrop = modal.clone();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(M::TOP))
        .occlude()
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
            backdrop.update(cx, |modal, cx| modal.cancel(cx));
        })
        .child(modal)
}

/// Submit the modal when Enter is pressed in `field`, while the
/// subscription is kept.
pub fn on_enter<M: Modal>(
    field: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<M>,
) -> Subscription {
    cx.subscribe_in(field, window, |modal, _, event: &InputEvent, window, cx| {
        if let InputEvent::PressEnter { .. } = event {
            modal.submit(window, cx);
        }
    })
}

/// The modal's card, `width` wide, headed by `title`, its parts going under
/// it in a column. Escape cancels it; a click inside is the modal's, not the
/// backdrop's.
pub fn card<M: Modal>(
    id: &'static str,
    width: f32,
    title: impl Into<SharedString>,
    cx: &Context<M>,
) -> Stateful<Div> {
    let theme = &crate::settings::get(cx).theme;
    div()
        .id(id)
        .w(px(width))
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(rgb(theme.pane_border))
        .bg(rgb(theme.pane_background))
        .text_color(rgb(theme.text))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                this.cancel(cx);
            }
        }))
        .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, _, cx| {
            cx.stop_propagation()
        })
        .child(div().text_base().child(title.into()))
}

/// What a field is, over it.
pub fn label(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_sm()
        .text_color(rgb(theme.title_text))
        .child(text.into())
}

/// A note in small, quiet text: what a choice does, or why one is off.
pub fn muted(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme.files_text_muted))
        .child(text.into())
}

/// The row of a dialog's buttons, at its bottom right.
pub fn buttons() -> Div {
    div()
        .flex()
        .flex_row()
        .gap(px(6.0))
        .items_center()
        .justify_end()
}

/// What is wrong, in the dialog: with what was filled in, or the last try.
pub fn problem(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_sm()
        .text_color(rgb(theme.files_error))
        .child(text.into())
}
