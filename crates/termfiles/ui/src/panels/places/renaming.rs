//! Typing the name of a place in its row: Places: Rename (`places::Rename`,
//! F2) puts a field in place of the name, all of it selected. Enter sets the
//! name typed, and so does focus leaving the field; Escape leaves it as it
//! was. One left empty goes back to the folder's own name. The folder is not
//! renamed.

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, Focusable, Subscription, Window, div, px};
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::actions::context;
use crate::places::{Edit, Place};

use super::{LINE, PlacesPanel};

/// The size of the field's text, which is the row's.
const TEXT: f32 = 14.0;

/// A name being typed in a row.
pub struct Renaming {
    place: Place,
    input: Entity<InputState>,
    _events: Subscription,
}

impl PlacesPanel {
    /// Type a name for `place`.
    pub fn rename(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = { crate::places::get(cx).iter() }.position(|known| *known == place) else {
            return;
        };
        self.put_cursor(row, cx);
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| {
            input.set_value(place.name.clone(), window, cx);
            input.set_selected_range(0..place.name.len(), cx);
            input.focus(window, cx);
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |panel, _input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Blur) {
                    panel.finish_rename(true, window, cx);
                }
            },
        );
        self.renaming = Some(Renaming {
            place,
            input,
            _events: events,
        });
        cx.notify();
    }

    /// End the name being typed, `set` saying whether with the name typed,
    /// and give the list focus if the field had it.
    pub fn finish_rename(&mut self, set: bool, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.rename_focused(window, cx);
        let Some(Renaming { place, input, .. }) = self.renaming.take() else {
            return;
        };
        if focused {
            self.focus.focus(window, cx);
        }
        cx.notify();
        let name = input.read(cx).value().to_string();
        if set && name != place.name {
            self.edit(Edit::Rename { place, name }, window, cx);
        }
    }

    /// Whether the name field has focus.
    pub fn rename_focused(&self, window: &Window, cx: &App) -> bool {
        self.renaming.as_ref().is_some_and(|renaming| {
            let focus = renaming.input.read(cx).focus_handle(cx);
            focus.contains_focused(window, cx)
        })
    }

    /// Where the first letter of the name being typed is drawn.
    #[cfg(feature = "testing")]
    pub fn typed_at(&self, cx: &App) -> Option<gpui::Bounds<gpui::Pixels>> {
        let input = &self.renaming.as_ref()?.input;
        input.read(cx).range_to_bounds(&(0..1))
    }

    /// The row whose name is being typed, and the field it is typed in.
    pub fn name_field(&self, cx: &App) -> Option<(usize, AnyElement)> {
        let renaming = self.renaming.as_ref()?;
        let row = { crate::places::get(cx).iter() }.position(|place| *place == renaming.place)?;
        let field = div()
            .key_context(context::PLACES_RENAME)
            .debug_selector(|| "place-name-field".to_string())
            .w_full()
            // One line tall, with the `Input` centered on it: that is taller,
            // whatever height it is given, and would put the text lower than
            // the name was.
            .h(px(LINE))
            .flex()
            .items_center()
            .child(
                Input::new(&renaming.input)
                    .appearance(false)
                    .p_0()
                    .w_full()
                    .min_w_0()
                    .line_height(px(LINE))
                    .text_size(px(TEXT)),
            );
        Some((row, field.into_any_element()))
    }
}
