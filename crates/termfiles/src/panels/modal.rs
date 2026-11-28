//! A modal over the window: a dialog drawn over everything else, near the
//! top, on a backdrop that takes the pointer from what is under it and
//! dismisses the dialog when clicked, as the palette's does. The Compress
//! modal ([`super::compress`]), the taken-name one ([`super::name_taken`])
//! and the password one ([`super::extract`]) are drawn this way.
//!
//! Each dialog is drawn on a [`card`], with its parts in the same look:
//! [`label`]s over its fields, [`muted`] notes, what is wrong as a
//! [`problem`], and its [`buttons`] at the bottom right.

use gpui::prelude::*;
use gpui::{
    Context, Div, Entity, KeyDownEvent, MouseButton, MouseDownEvent, Render, SharedString,
    Stateful, div, px, rgb,
};

use crate::settings::{Settings, Theme};

/// `dialog`, `top` pixels down, over a backdrop whose click does `dismiss`
/// to it.
pub(super) fn modal<V: Render>(
    dialog: Entity<V>,
    top: f32,
    dismiss: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> impl IntoElement {
    let backdrop = dialog.clone();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(top))
        .occlude()
        .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _, cx| {
            backdrop.update(cx, |dialog, cx| dismiss(dialog, cx));
        })
        .child(dialog)
}

/// A dialog's card, `width` wide, headed by `title`, its parts going under
/// it in a column. Escape does `cancel`; a click inside is the dialog's,
/// not the backdrop's.
pub(super) fn card<V: 'static>(
    id: &'static str,
    width: f32,
    title: impl Into<SharedString>,
    cancel: fn(&mut V, &mut Context<V>),
    cx: &Context<V>,
) -> Stateful<Div> {
    let theme = &Settings::get(cx).theme;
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
        .text_color(rgb(theme.foreground))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                cancel(this, cx);
            }
        }))
        .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, _, cx| {
            cx.stop_propagation()
        })
        .child(div().text_base().child(title.into()))
}

/// What a field is, over it.
pub(super) fn label(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_sm()
        .text_color(rgb(theme.title_text))
        .child(text.into())
}

/// A note in small, quiet text: what a choice does, or why one is off.
pub(super) fn muted(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme.files_text_muted))
        .child(text.into())
}

/// The row of a dialog's buttons, at its bottom right.
pub(super) fn buttons() -> Div {
    div()
        .flex()
        .flex_row()
        .gap(px(6.0))
        .items_center()
        .justify_end()
}

/// What is wrong, in the dialog: with what was filled in, or the last try.
pub(super) fn problem(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .text_sm()
        .text_color(rgb(theme.files_error))
        .child(text.into())
}
