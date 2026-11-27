//! A file pane's search bar: the field a name filter is typed in, under the
//! pane's header, and what opens and closes it.
//!
//! Typing a character while the listing has the keyboard opens the bar
//! with that character in it; Ctrl+F (`files::Search`) opens it empty, or
//! goes back to it. What is typed narrows the rows to the names matching it
//! fuzzily, best first (`FilesPane::set_filter`), and edits as any field's
//! text does. The bar stays open however much of it is deleted, until
//! Escape (`files::CloseSearch`) or its × closes it, or the pane goes to
//! another directory. From the field the arrows, Shift with them and Enter
//! still move about the listing, by bindings in its context
//! (`crate::keymap`).
//!
//! The field is gpui-component's `Input`, which brings an input method's
//! text, pasting and editing with it. It is drawn without its own frame,
//! inside a bar of the pane's own: a search icon, the field, how many names
//! match of how many, and a button that closes it.

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, Focusable as _, IntoElement, KeyDownEvent, SharedString, Subscription,
    Window, div, px, rgb, rgba,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, IconName, Sizable as _};

use crate::actions::context;
use crate::actions::files::{CloseSearch, FocusList, Search};
use crate::settings::Theme;

use super::FilesPanel;

/// The search bar's field, made the first time the bar opens and kept
/// after.
pub(super) struct SearchField {
    input: Entity<InputState>,
    /// Drawn and narrowing the rows; a closed bar keeps its field for next
    /// time.
    open: bool,
    _changes: Subscription,
}

impl FilesPanel {
    /// Whether the search bar is open.
    pub(in crate::panels) fn searching(&self) -> bool {
        self.search.as_ref().is_some_and(|field| field.open)
    }

    /// Whether the search bar's field has the keyboard.
    pub(super) fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.as_ref().is_some_and(|field| {
            field
                .input
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        })
    }

    /// Open the search bar, or go back to it, and give it the keyboard, with
    /// `typed` added to what is in it.
    pub(super) fn open_search(
        &mut self,
        typed: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.search.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search names"));
            let changes = cx.subscribe(&input, |panel, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && panel.searching() {
                    let text = input.read(cx).value();
                    panel.pane.update(cx, |pane, _| pane.set_filter(&text));
                    cx.notify();
                }
            });
            SearchField {
                input,
                open: false,
                _changes: changes,
            }
        });
        let reopened = !field.open;
        field.open = true;
        field.input.update(cx, |input, cx| {
            if reopened {
                input.set_value("", window, cx);
            }
            if let Some(typed) = typed {
                input.insert(typed.to_owned(), window, cx);
            }
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Close the search bar, showing every row again, and give the listing
    /// the keyboard if the field had it.
    pub(super) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.searching() {
            return;
        }
        if self.search_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        if let Some(field) = self.search.as_mut() {
            field.open = false;
        }
        self.pane.update(cx, |pane, _| pane.set_filter(""));
        cx.notify();
    }

    /// The filter is gone with the directory it narrowed (see
    /// `FilesPane::set_cwd`): mark the bar closed. Without a window to move
    /// the keyboard, [`Self::search_bar`] does that when it next draws.
    pub(super) fn forget_search(&mut self) {
        if let Some(field) = self.search.as_mut() {
            field.open = false;
        }
    }

    /// The bar to draw under the header while it is open.
    pub(super) fn search_bar(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let focused = self.search_focused(window, cx);
        if !self.searching() && focused {
            // A bar closed while its field had the keyboard (the pane moved
            // away under it) gives the keyboard back to the listing.
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        let field = self.search.as_ref().filter(|field| field.open)?;
        let pane = self.pane.read(cx);
        let count = SharedString::from(format!("{} / {}", pane.rows().len(), pane.entries().len()));
        let (text, muted) = (rgb(theme.files_text), rgb(theme.files_text_muted));
        // The bar's frame: a faint wash of the text color, which lifts it off
        // the pane, ringed in the directory color while it has the keyboard.
        let wash = rgba(theme.files_text << 8 | 0x0f);
        let ring = if focused {
            rgb(theme.files_directory)
        } else {
            rgb(theme.files_border)
        };
        let mut keys = gpui::KeyContext::default();
        keys.add(context::FILES_SEARCH);
        if crate::settings::Settings::get(cx).files.vim_keys {
            keys.add(context::VIM);
        }
        Some(
            div()
                .key_context(keys)
                .px_2()
                .py(px(6.0))
                .border_b_1()
                .border_color(rgb(theme.files_border))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .h(px(28.0))
                        .pl_2()
                        .pr(px(2.0))
                        .rounded(px(6.0))
                        .bg(wash)
                        .border_1()
                        .border_color(ring)
                        // The field's typed text takes the color around it.
                        .text_color(text)
                        .child(Icon::new(IconName::Search).xsmall().text_color(muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&field.input).appearance(false).small()),
                        )
                        .child(div().flex_none().text_xs().text_color(muted).child(count))
                        .child(
                            Button::new("close-search")
                                .icon(IconName::Close)
                                .xsmall()
                                .ghost()
                                .tooltip("Close search (Escape)")
                                .on_click(cx.listener(|panel, _, window, cx| {
                                    panel.close_search(window, cx);
                                })),
                        ),
                ),
        )
    }

    /// A character typed while the listing has the keyboard: open the search
    /// bar with it, or add it to the bar open already, which then takes the
    /// keyboard.
    pub(super) fn type_to_search(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let held = &keystroke.modifiers;
        if held.control || held.alt || held.platform || held.function {
            return;
        }
        let Some(text) = keystroke.key_char.as_deref() else {
            return;
        };
        // In the field, the field takes it.
        // With vim's keys a character is a command, bound or not; the bar is
        // `/`.
        if crate::settings::Settings::get(cx).files.vim_keys {
            return;
        }
        if text.chars().any(char::is_control) || !self.focus.is_focused(window) {
            return;
        }
        self.open_search(Some(text), window, cx);
        cx.stop_propagation();
    }

    pub(super) fn search(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(None, window, cx);
    }

    /// Leave the search field for the listing, keeping the bar and what it
    /// narrowed the rows to, so the listing's keys act on the rows found.
    pub(super) fn focus_list(
        &mut self,
        _: &FocusList,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search_focused(window, cx) {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn close_search_action(
        &mut self,
        _: &CloseSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_search(window, cx);
    }
}
