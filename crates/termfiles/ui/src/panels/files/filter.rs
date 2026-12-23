//! A file pane's search bar: the field a name filter is typed in, under the
//! pane's header, and what opens and closes it.
//!
//! Typing a character while the listing has focus opens the bar
//! with that character in it; Ctrl+F (`files::Search`) opens it empty, or
//! goes back to it. What is typed narrows the rows to the names matching it
//! fuzzily, best first (the core's `set_filter`), and edits as any field's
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
    Window, div, px, rgb,
};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, IconName, Sizable as _};

use crate::actions::context;
use crate::actions::files::{CloseSearch, FocusList, Search};
use crate::settings::Theme;
use crate::shortcut;

use super::super::dock::chrome::field_frame;
use super::FilesPanel;
use termfiles_files_protocol::Command;

/// The search bar's field, made the first time the bar opens and kept
/// after.
pub struct SearchField {
    input: Entity<InputState>,
    /// Drawn and narrowing the rows; a closed bar keeps its field for next
    /// time.
    open: bool,
    _changes: Subscription,
}

impl SearchField {
    /// An empty one, closed.
    fn new(window: &mut Window, cx: &mut Context<FilesPanel>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search names"));
        let changes = cx.subscribe(&input, |panel, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && panel.searching() {
                let text = input.read(cx).value();
                panel.send(Command::SetFilter(text.to_string()), cx);
            }
        });
        Self {
            input,
            open: false,
            _changes: changes,
        }
    }
}

impl FilesPanel {
    /// Whether the search bar is open.
    pub fn searching(&self) -> bool {
        self.search.as_ref().is_some_and(|field| field.open)
    }

    /// Whether the search bar's field has focus.
    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.search.as_ref().is_some_and(|field| {
            field
                .input
                .read(cx)
                .focus_handle(cx)
                .contains_focused(window, cx)
        })
    }

    /// Open the search bar, or go back to it, and give it focus, with
    /// `typed` added to what is in it.
    pub fn open_search(
        &mut self,
        typed: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self
            .search
            .get_or_insert_with(|| SearchField::new(window, cx));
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

    /// Make the search bar's field again in `window`, with what was typed in it:
    /// a field knows that it has focus only in the window it was made in.
    pub fn renew_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.search_focused(window, cx);
        let Some(before) = self.search.take().filter(|field| field.open) else {
            return;
        };
        let text = before.input.read(cx).value();
        let mut field = SearchField::new(window, cx);
        field.input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            if focused {
                input.focus(window, cx);
            }
        });
        field.open = true;
        self.search = Some(field);
        cx.notify();
    }

    /// Close the search bar, showing every row again, and give the listing
    /// focus if the field had it.
    pub fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.searching() {
            return;
        }
        if self.search_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        if let Some(field) = self.search.as_mut() {
            field.open = false;
        }
        self.send(Command::SetFilter(String::new()), cx);
    }

    /// The filter is cleared with the directory it narrowed (see
    /// `Command::GoTo`): mark the bar closed. Without a window to move
    /// focus, [`Self::search_bar`] does that when it next draws.
    pub fn forget_search(&mut self) {
        if let Some(field) = self.search.as_mut() {
            field.open = false;
        }
    }

    /// The bar to draw under the header while it is open.
    /// The × button's tooltip, naming the key that closes the bar from its
    /// field: looked up from the field, so it is named while the listing
    /// has focus too.
    pub fn close_search_tip(&self, window: &Window, cx: &App) -> String {
        let keys = self.search.as_ref().and_then(|field| {
            let focus = field.input.read(cx).focus_handle(cx);
            shortcut::text_for_action_in(&CloseSearch, &focus, window)
        });
        shortcut::named_with("Close search", keys)
    }

    pub fn search_bar(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let focused = self.search_focused(window, cx);
        if !self.searching() && focused {
            // A bar closed while its field had focus (the pane moved
            // away under it) gives focus back to the listing.
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        let field = self.search.as_ref().filter(|field| field.open)?;
        let pane = self.pane.read(cx).state();
        let count = SharedString::from(format!("{} / {}", pane.rows().len(), pane.entries().len()));
        let muted = rgb(theme.files_text_muted);
        let close = self.close_search_tip(window, cx);
        let mut keys = gpui::KeyContext::default();
        keys.add(context::FILES_SEARCH);
        if crate::settings::get(cx).files.vim_keys {
            keys.add(context::VIM);
        }
        Some(
            div().key_context(keys).child(
                field_frame(theme, focused)
                    // The icon over the rows' icons, as large, and what
                    // is typed over their names.
                    .gap(px(6.0))
                    .pl(px(5.0))
                    .pr(px(2.0))
                    .child(Icon::new(IconName::Search).size(px(14.0)).text_color(muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&field.input).appearance(false).small().px_0()),
                    )
                    .child(div().flex_none().text_xs().text_color(muted).child(count))
                    .child(
                        Button::new("close-search")
                            .icon(IconName::Close)
                            .xsmall()
                            .ghost()
                            .tooltip(close)
                            .on_click(cx.listener(|panel, _, window, cx| {
                                panel.close_search(window, cx);
                            })),
                    ),
            ),
        )
    }

    /// A character typed while the listing has focus: open the search
    /// bar with it, or add it to the bar open already, which then takes
    /// focus.
    pub fn type_to_search(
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
        if crate::settings::get(cx).files.vim_keys {
            return;
        }
        if text.chars().any(char::is_control) || !self.focus.is_focused(window) {
            return;
        }
        self.open_search(Some(text), window, cx);
        cx.stop_propagation();
    }

    pub fn search(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(None, window, cx);
    }

    /// Leave the search field for the listing, keeping the bar and what it
    /// narrowed the rows to, so the listing's keys act on the rows found.
    pub fn focus_list(&mut self, _: &FocusList, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_focused(window, cx) {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub fn close_search_action(
        &mut self,
        _: &CloseSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_search(window, cx);
    }
}
