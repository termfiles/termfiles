//! A modal over the window: a dialog drawn over everything else, near the
//! top, on a backdrop that takes the pointer from what is under it and
//! dismisses the dialog when clicked, as the palette's does. The Compress
//! modal ([`super::compress`]) and the taken-name one ([`super::name_taken`])
//! are drawn this way; a click inside a dialog is its own.

use gpui::prelude::*;
use gpui::{Entity, MouseButton, MouseDownEvent, Render, div, px};

/// `dialog`, `top` pixels down, over a backdrop whose click does `dismiss`
/// to it.
pub(super) fn modal<V: Render>(
    dialog: Entity<V>,
    top: f32,
    dismiss: impl Fn(&mut V, &mut gpui::Context<V>) + 'static,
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
