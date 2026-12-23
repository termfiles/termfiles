//! A terminal's search bar: the field over the top right of the screen that
//! what to search for is typed in, and going from match to match.
//!
//! The core searches the scrollback and the screen (`Command::Search`), brings
//! the match gone to into view, and goes on searching what is printed. The bar
//! is over the text, and takes no rows of it: another number of them would have
//! the program draw its screen anew.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, IconName, Sizable as _};
use termfiles_terminal_protocol::Matches;

use super::*;
use crate::actions::terminal::{CloseSearch, NextMatch, PreviousMatch, Search};
use crate::panels::dock::chrome::field_frame;
use crate::shortcut;

/// How wide the bar is at most, and how far it is from the pane's edges.
const WIDTH: Pixels = px(320.0);
const AWAY: Pixels = px(6.0);

/// The bar, while it is open.
pub struct SearchBar {
    input: Entity<InputState>,
    _changes: Subscription,
}

impl SearchBar {
    fn new(text: &str, window: &mut Window, cx: &mut Context<TerminalPanel>) -> Self {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Search");
            input.set_value(text.to_string(), window, cx);
            input
        });
        let changes = cx.subscribe(&input, |panel, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                panel.send_search(Command::Search(text), cx);
            }
        });
        Self {
            input,
            _changes: changes,
        }
    }

    fn is_focused(&self, window: &Window, cx: &App) -> bool {
        let focus = self.input.read(cx).focus_handle(cx);
        focus.contains_focused(window, cx)
    }
}

/// How many matches there are, and which is gone to.
fn counted(matches: Matches) -> String {
    format!("{} / {}", matches.current.unwrap_or(0), matches.count)
}

impl TerminalPanel {
    /// Whether what is typed goes to the search bar.
    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        let bar = self.search.as_ref();
        bar.is_some_and(|bar| bar.is_focused(window, cx))
    }

    /// Have the core search or go to a match, which may scroll to another
    /// place: a scroll under way ends there.
    fn send_search(&mut self, command: Command, cx: &mut Context<Self>) {
        self.wheel.stop();
        self.output_scroll = None;
        self.pane
            .update(cx, |terminal, cx| terminal.send(command, cx));
        self.find_hyperlink(cx);
        cx.notify();
    }

    /// Open the search bar, or go back to it.
    pub fn open_search(&mut self, _: &Search, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            self.search = Some(SearchBar::new("", window, cx));
            self.send_search(Command::Search(String::new()), cx);
        }
        if let Some(bar) = &self.search {
            bar.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Close the search bar, and give the terminal focus if the bar had it.
    pub fn close_search(&mut self, _: &CloseSearch, window: &mut Window, cx: &mut Context<Self>) {
        let was_focused = self.search_focused(window, cx);
        if self.search.take().is_none() {
            return;
        }
        if was_focused {
            self.focus.focus(window, cx);
        }
        self.send_search(Command::EndSearch, cx);
    }

    /// Make the bar again in `window`, with what was typed in it: a field knows
    /// that it has focus only in the window it was made in.
    pub fn renew_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(before) = self.search.take() else {
            return;
        };
        let text = before.input.read(cx).value();
        let was_focused = before.is_focused(window, cx);
        let bar = SearchBar::new(&text, window, cx);
        if was_focused {
            bar.input.update(cx, |input, cx| input.focus(window, cx));
        }
        self.search = Some(bar);
        cx.notify();
    }

    /// Search the terminal started again for what the bar has.
    pub(super) fn search_again(&mut self, cx: &mut Context<Self>) {
        if let Some(bar) = &self.search {
            let text = bar.input.read(cx).value().to_string();
            self.send_search(Command::Search(text), cx);
        }
    }

    pub fn previous_match(
        &mut self,
        _: &PreviousMatch,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.go_to_match(true, cx);
    }

    pub fn next_match(&mut self, _: &NextMatch, _window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_match(false, cx);
    }

    fn go_to_match(&mut self, back: bool, cx: &mut Context<Self>) {
        if self.search.is_some() {
            self.send_search(Command::GoToMatch { back }, cx);
        }
    }

    /// Paste into the bar's field, if it has focus.
    pub(super) fn paste_to_search(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bar) = self
            .search
            .as_ref()
            .filter(|bar| bar.is_focused(window, cx))
        else {
            return false;
        };
        let line = text.lines().next().unwrap_or_default().to_string();
        bar.input
            .update(cx, |input, cx| input.insert(line, window, cx));
        true
    }

    /// The bar, to draw over the screen while it is open.
    pub(super) fn search_bar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let bar = self.search.as_ref()?;
        let matches = self.pane.read(cx).matches().unwrap_or_default();
        let theme = &crate::settings::get(cx).theme;
        let muted = rgb(theme.files_text_muted);
        let field = bar.input.read(cx).focus_handle(cx);
        let tip = |name: &str, action: &dyn gpui::Action| {
            let keys = shortcut::text_for_action_in(action, &field, window);
            shortcut::named_with(name, keys)
        };
        let button = |id: &'static str, icon: IconName, tip: String| {
            Button::new(id).icon(icon).xsmall().ghost().tooltip(tip)
        };
        let previous = button(
            "previous-match",
            IconName::ChevronUp,
            tip("Previous match", &PreviousMatch),
        );
        let next = button(
            "next-match",
            IconName::ChevronDown,
            tip("Next match", &NextMatch),
        );
        let close = button(
            "close-search",
            IconName::Close,
            tip("Close search", &CloseSearch),
        );
        let frame = field_frame(theme, bar.is_focused(window, cx))
            .gap(px(6.0))
            .pl(px(5.0))
            .pr(px(2.0))
            .child(Icon::new(IconName::Search).size(px(14.0)).text_color(muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&bar.input).appearance(false).small().px_0()),
            )
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(muted)
                    .child(counted(matches)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .child(previous.on_click(cx.listener(|panel, _, _, cx| {
                        panel.go_to_match(true, cx);
                    })))
                    .child(next.on_click(cx.listener(|panel, _, _, cx| {
                        panel.go_to_match(false, cx);
                    })))
                    .child(close.on_click(cx.listener(|panel, _, window, cx| {
                        panel.close_search(&CloseSearch, window, cx);
                    }))),
            );
        Some(
            div()
                .absolute()
                .top(AWAY)
                .left(AWAY)
                .right(AWAY)
                .flex()
                .justify_end()
                .child(
                    div()
                        .key_context(context::TERMINAL_SEARCH)
                        // The pointer over the bar is not on the text under it.
                        .occlude()
                        .w_full()
                        .max_w(WIDTH)
                        .rounded(px(8.0))
                        .shadow_md()
                        .bg(rgb(theme.terminal_background))
                        .child(frame),
                ),
        )
    }
}
