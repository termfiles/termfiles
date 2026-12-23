//! A terminal's search bar: the field over the top right of the screen that
//! what to search for is typed in, and going from match to match.
//!
//! The core searches the scrollback and the screen (`Command::Search`), brings
//! the match gone to into view, and goes on searching what is printed. The bar
//! is over the text, and takes no rows of it: another number of them would have
//! the program draw its screen anew.
//!
//! It can search the output of one command alone, which the bar then says.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Selectable as _, Sizable as _};
use termfiles_terminal_protocol::{Matches, Query};

use super::*;
use crate::actions::terminal::{
    CloseSearch, NextMatch, PreviousMatch, Search, SearchLastOutput, SearchOutput,
    ToggleSearchCase, ToggleSearchRegex, WidenSearch,
};
use crate::panels::dock::chrome::field_frame;
use crate::shortcut;

/// How wide the bar is at most, and how far it is from the pane's edges.
const WIDTH: Pixels = px(440.0);
const AWAY: Pixels = px(6.0);

/// How to search for what is typed.
#[derive(Clone, Copy, Default)]
pub struct SearchOptions {
    match_case: bool,
    is_regex: bool,
}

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
        let changes = cx.subscribe(&input, |panel, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                panel.search_again(cx);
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

/// How many matches there are, and which is gone to, or that what is typed is
/// no regular expression, as it often is halfway.
fn counted(matches: &Matches) -> String {
    if matches.problem.is_some() {
        return "not a pattern".into();
    }
    let more = if matches.has_more { "+" } else { "" };
    let current = matches.current.unwrap_or(0);
    format!("{current} / {}{more}", matches.count)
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
            self.search_again(cx);
        }
        if let Some(bar) = &self.search {
            bar.input.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub fn search_output(
        &mut self,
        action: &SearchOutput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_only(Some(action.0), window, cx);
    }

    pub fn search_last_output(
        &mut self,
        _: &SearchLastOutput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_only(None, window, cx);
    }

    /// Search only the output at `row`, or with `None` the last one, for what
    /// the bar has, opening it if it is not.
    fn search_only(&mut self, row: Option<u16>, window: &mut Window, cx: &mut Context<Self>) {
        let is_there = { &self.pane }.update(cx, |terminal, cx| terminal.search_output(row, cx));
        if is_there {
            return self.open_search(&Search, window, cx);
        }
        let workspace = self.workspace.clone();
        // It may read this panel, which is being updated now.
        window.defer(cx, move |_, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                let why = "There is no command's output to search".to_string();
                let _ = workspace.show_notice(Err(why), cx);
            });
        });
    }

    /// Search the whole terminal again.
    pub fn widen_search(&mut self, _: &WidenSearch, _window: &mut Window, cx: &mut Context<Self>) {
        self.send_search(Command::WidenSearch, cx);
    }

    pub fn toggle_search_case(
        &mut self,
        _: &ToggleSearchCase,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_options.match_case ^= true;
        self.search_again(cx);
    }

    pub fn toggle_search_regex(
        &mut self,
        _: &ToggleSearchRegex,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_options.is_regex ^= true;
        self.search_again(cx);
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

    /// Search for what the bar has, if it is open.
    pub(super) fn search_again(&mut self, cx: &mut Context<Self>) {
        let SearchOptions {
            match_case,
            is_regex,
        } = self.search_options;
        if let Some(bar) = &self.search {
            let query = Query {
                text: bar.input.read(cx).value().to_string(),
                match_case,
                is_regex,
            };
            self.send_search(Command::Search(query), cx);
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
        let match_case = Button::new("search-case")
            .label("Aa")
            .xsmall()
            .ghost()
            .selected(self.search_options.match_case)
            .tooltip(tip("Match case", &ToggleSearchCase));
        let regex = Button::new("search-regex")
            .label(".*")
            .xsmall()
            .ghost()
            .selected(self.search_options.is_regex)
            .tooltip(tip("Regular expression", &ToggleSearchRegex));
        let everywhere = matches.in_output.then(|| {
            Button::new("search-everywhere")
                .label("In output")
                .icon(IconName::Close)
                .xsmall()
                .ghost()
                .selected(true)
                .tooltip(tip("Search the whole terminal", &WidenSearch))
        });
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
            .children(everywhere.map(|everywhere| {
                everywhere.on_click(cx.listener(|panel, _, window, cx| {
                    panel.widen_search(&WidenSearch, window, cx);
                }))
            }))
            .child(
                div()
                    .id("search-count")
                    .flex_none()
                    .text_xs()
                    .text_color(match matches.problem {
                        Some(_) => rgb(theme.files_error),
                        None => muted,
                    })
                    .child(counted(&matches))
                    .when_some(matches.problem, |count, problem| {
                        count.tooltip(move |window, cx| {
                            Tooltip::new(problem.clone()).build(window, cx)
                        })
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .child(match_case.on_click(cx.listener(|panel, _, window, cx| {
                        panel.toggle_search_case(&ToggleSearchCase, window, cx);
                    })))
                    .child(regex.on_click(cx.listener(|panel, _, window, cx| {
                        panel.toggle_search_regex(&ToggleSearchRegex, window, cx);
                    })))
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
