//! The command palette: every command that works where the keyboard is, by
//! name, with the key it is bound to — and the same box asking for a name,
//! or for one of a list, when a command needs one.
//!
//! The palette is gpui-component's `Command`, but its items do not carry
//! their actions. That component dispatches a chosen action from where the
//! keyboard is — its own search field — and a panel's actions (`terminal::Copy`,
//! `files::Open`) are handled on that panel, which is not on that path. So the
//! palette remembers the element that had the keyboard when it opened, and
//! running a command gives the keyboard back to it first and dispatches from
//! there: the command acts on the panel it was asked for from.
//!
//! The list is decided when the palette opens: a command is offered if
//! something on the path to that element handles it, so a terminal's
//! commands appear when a terminal had the keyboard and not otherwise.

use std::path::PathBuf;

use crate::shortcut::Shortcut;
use gpui::prelude::*;
use gpui::{
    Action, App, Entity, FocusHandle, IntoElement, SharedString, Subscription, Window, div, img,
    px, rgb, svg,
};
use gpui_kit::component::command::{Command, CommandItem, CommandState};

use crate::actions::COMMANDS;
use crate::settings::Theme;

/// What a pick's row is drawn after.
#[derive(Clone, Debug, PartialEq)]
pub enum RowIcon {
    /// An image file, as an application's icon is.
    Image(PathBuf),
    /// One of the embedded icons, by its asset path (`icons/bot.svg`),
    /// drawn in the text's color.
    Svg(SharedString),
}

/// The palette while it is open.
pub struct Palette {
    state: Entity<CommandState>,
    /// What had the keyboard when the palette opened, and gets it back.
    target: Option<FocusHandle>,
    mode: Mode,
    /// Redraws whoever shows the palette when the query changes, for a list
    /// made from the query.
    _query: Option<Subscription>,
}

enum Mode {
    /// Commands to run.
    Commands(Vec<Entry>),
    /// A layout name to save under, typed or picked from these.
    LayoutName { existing: Vec<String> },
    /// A line of text, typed: one row, `label` and the text, confirms it.
    Text {
        prompt: &'static str,
        label: &'static str,
    },
    /// One of these, by its place in the list.
    Pick {
        prompt: &'static str,
        choices: Vec<String>,
        /// An icon for each choice, drawn before it, when the list has them:
        /// an image or an embedded icon, or `None` for a choice without one.
        icons: Option<Vec<Option<RowIcon>>>,
    },
}

struct Entry {
    title: &'static str,
    action: Box<dyn Action>,
    /// The key bound to it where it will run.
    key: Option<Shortcut>,
}

/// What confirming a row asked for.
pub enum Chosen {
    /// A command, which has been dispatched.
    Ran,
    /// A layout name; nothing is saved yet.
    LayoutName(String),
    /// The text typed for an `ask_text`.
    Text(String),
    /// The choice at this place in the list a pick was opened with.
    Picked(usize),
}

impl Palette {
    /// Open over whatever has the keyboard now, and take the keyboard.
    pub fn open(window: &mut Window, cx: &mut App) -> Self {
        let target = window.focused(cx);
        let entries = COMMANDS
            .iter()
            .filter_map(|command| {
                let action = crate::keymap::build_action(command.action, None, &*cx).ok()?;
                let available = match &target {
                    Some(target) => window.is_action_available_in(action.as_ref(), target),
                    // Nothing has the keyboard: only the window's own
                    // commands can mean anything.
                    None => command.action.starts_with("workspace::"),
                };
                available.then(|| Entry {
                    title: command.title,
                    key: target.as_ref().and_then(|target| {
                        Shortcut::for_action_in(action.as_ref(), target, window)
                    }),
                    action,
                })
            })
            .collect();
        Self::with_mode(Mode::Commands(entries), target, window, cx)
    }

    /// Open asking for a layout name, offering `existing` to replace.
    ///
    /// `on_query` runs on each change to what is typed: the rows are made
    /// from it, so whoever draws the palette has to draw again.
    pub fn ask_layout_name(
        existing: Vec<String>,
        on_query: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let target = window.focused(cx);
        let mut palette = Self::with_mode(Mode::LayoutName { existing }, target, window, cx);
        palette._query = Some(cx.observe(&palette.state, move |_, cx| on_query(cx)));
        palette
    }

    /// Open asking for a line of text under `prompt`, `initial` in the field
    /// to start from. The one row is `label` and what is typed; `on_query`
    /// runs on each change to it, since the row is made from it.
    pub fn ask_text(
        prompt: &'static str,
        label: &'static str,
        initial: &str,
        on_query: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let target = window.focused(cx);
        let mut palette = Self::with_mode(Mode::Text { prompt, label }, target, window, cx);
        let initial = initial.to_owned();
        palette
            .state
            .update(cx, |state, cx| state.set_query(initial, window, cx));
        palette._query = Some(cx.observe(&palette.state, move |_, cx| on_query(cx)));
        palette
    }

    /// Open asking for one of `choices`, under `prompt`; the one confirmed
    /// comes back as [`Chosen::Picked`] with its place in the list.
    pub fn pick(
        prompt: &'static str,
        choices: Vec<String>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let target = window.focused(cx);
        let mode = Mode::Pick {
            prompt,
            choices,
            icons: None,
        };
        Self::with_mode(mode, target, window, cx)
    }

    /// [`Self::pick`], with each choice drawn after its icon, or `None` for a
    /// choice that has none (a stand-in is drawn).
    pub fn pick_with_icons(
        prompt: &'static str,
        choices: Vec<(String, Option<RowIcon>)>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let target = window.focused(cx);
        let (choices, icons) = choices.into_iter().unzip();
        let mode = Mode::Pick {
            prompt,
            choices,
            icons: Some(icons),
        };
        Self::with_mode(mode, target, window, cx)
    }

    fn with_mode(
        mode: Mode,
        target: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        state.update(cx, |state, cx| state.focus(window, cx));
        Self {
            state,
            target,
            mode,
            _query: None,
        }
    }

    /// The titles offered, in order.
    #[cfg(test)]
    pub fn titles(&self, cx: &App) -> Vec<String> {
        self.rows(cx).into_iter().map(|row| row.title).collect()
    }

    /// Each row's icon, for a pick with icons: `Some(None)` for a row without.
    #[cfg(test)]
    pub fn icons(&self, cx: &App) -> Vec<Option<Option<RowIcon>>> {
        self.rows(cx).into_iter().map(|row| row.icon).collect()
    }

    /// Give the keyboard back to what had it before the palette opened.
    pub fn restore_focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(target) = &self.target {
            target.focus(window, cx);
        }
    }

    /// Close and act on `row`. The palette is consumed: it is gone, and the
    /// keyboard back where it was, before a command runs.
    pub fn confirm(self, row: usize, window: &mut Window, cx: &mut App) -> Option<Chosen> {
        let chosen = match &self.mode {
            Mode::Commands(entries) => {
                let action = entries.get(row)?.action.boxed_clone();
                self.restore_focus(window, cx);
                // Deferred by gpui to after this dispatch, by which time the
                // focus above is in place, so the action starts from the
                // target's element.
                window.dispatch_action(action, cx);
                Chosen::Ran
            }
            Mode::LayoutName { .. } => {
                let name = self.rows(cx).into_iter().nth(row)?.name?;
                self.restore_focus(window, cx);
                Chosen::LayoutName(name)
            }
            Mode::Text { .. } => {
                let text = self.rows(cx).into_iter().nth(row)?.name?;
                self.restore_focus(window, cx);
                Chosen::Text(text)
            }
            Mode::Pick { choices, .. } => {
                if row >= choices.len() {
                    return None;
                }
                self.restore_focus(window, cx);
                Chosen::Picked(row)
            }
        };
        Some(chosen)
    }

    /// What the palette lists now.
    fn rows(&self, cx: &App) -> Vec<Row> {
        match &self.mode {
            Mode::Commands(entries) => entries
                .iter()
                .map(|entry| Row {
                    title: entry.title.to_string(),
                    key: entry.key.clone(),
                    name: None,
                    icon: None,
                })
                .collect(),
            Mode::Pick { choices, icons, .. } => choices
                .iter()
                .enumerate()
                .map(|(at, choice)| Row {
                    title: choice.clone(),
                    key: None,
                    name: None,
                    icon: icons.as_ref().map(|icons| icons.get(at).cloned().flatten()),
                })
                .collect(),
            Mode::Text { label, .. } => {
                let query = self.state.read(cx).query(cx).trim().to_string();
                if query.is_empty() {
                    return Vec::new();
                }
                vec![Row {
                    title: format!("{label} “{query}”"),
                    key: None,
                    name: Some(query),
                    icon: None,
                }]
            }
            Mode::LayoutName { existing } => {
                let query = self.state.read(cx).query(cx).trim().to_string();
                let replace = |name: &str| Row {
                    title: format!("Replace “{name}”"),
                    key: None,
                    name: Some(name.to_string()),
                    icon: None,
                };
                let mut rows = Vec::new();
                if !query.is_empty() && !existing.contains(&query) {
                    rows.push(Row {
                        title: format!("Save as “{query}”"),
                        key: None,
                        name: Some(query.clone()),
                        icon: None,
                    });
                }
                // The one typed exactly first, then the rest that match.
                rows.extend(
                    existing
                        .iter()
                        .filter(|name| **name == query)
                        .map(|name| replace(name)),
                );
                rows.extend(
                    existing
                        .iter()
                        .filter(|name| **name != query && name.contains(&query))
                        .map(|name| replace(name)),
                );
                rows
            }
        }
    }

    /// The palette's box. `confirm` gets the chosen row, `cancel` is Escape
    /// on an empty query; both are the workspace's to act on.
    pub fn render<Confirm, Cancel>(
        &self,
        theme: &Theme,
        confirm: Confirm,
        cancel: Cancel,
        cx: &App,
    ) -> impl IntoElement + use<Confirm, Cancel>
    where
        Confirm: Fn(usize, &mut Window, &mut App) + 'static,
        Cancel: Fn(&mut Window, &mut App) + 'static,
    {
        let muted = rgb(theme.pane_border);
        let text = rgb(theme.foreground);
        let items = self.rows(cx).into_iter().map(move |row| {
            let title = SharedString::from(row.title);
            let key = row.key;
            let icon = row.icon;
            CommandItem::new()
                .label(title.clone())
                .child(move |_window, _cx| {
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .w_full()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .when_some(icon.clone(), |this, icon| {
                                    this.child(row_icon(icon, muted, text))
                                })
                                .child(title.clone()),
                        )
                        .children(key.clone())
                })
        });
        let (placeholder, filterable) = match self.mode {
            Mode::Commands(_) => ("Run a command", true),
            // The rows are made from the query already.
            Mode::LayoutName { .. } => ("Name the layout to save", false),
            Mode::Text { prompt, .. } => (prompt, false),
            Mode::Pick { prompt, .. } => (prompt, true),
        };
        let command = Command::new(&self.state)
            .items(items)
            .placeholder(placeholder)
            .filterable(filterable)
            .bordered(false)
            .on_confirm(move |path, window, cx| confirm(path.row, window, cx))
            .on_cancel(cancel);
        div()
            .w(px(560.0))
            .rounded(px(theme.pane_radius))
            .border_1()
            .border_color(rgb(theme.pane_border))
            .bg(rgb(theme.pane_background))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::rgba(0x00000080).into(),
                offset: gpui::point(px(0.0), px(8.0)),
                blur_radius: px(24.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .overflow_hidden()
            .child(command)
    }
}

/// One row as listed.
struct Row {
    title: String,
    key: Option<Shortcut>,
    /// For a name prompt, the name this row saves under.
    name: Option<String>,
    /// For a pick with icons, this row's: `Some(None)` for one without.
    icon: Option<Option<RowIcon>>,
}

/// A pick row's icon, 20 pixels square: the image, an embedded icon in
/// `text`'s color, or a faint rounded square standing in for one the row
/// has not.
fn row_icon(icon: Option<RowIcon>, muted: gpui::Rgba, text: gpui::Rgba) -> impl IntoElement {
    let slot = div().flex_none().size(px(20.0));
    match icon {
        Some(RowIcon::Image(path)) => slot.child(img(path).size_full()),
        Some(RowIcon::Svg(path)) => slot
            .flex()
            .items_center()
            .justify_center()
            .child(svg().path(path).size(px(16.0)).text_color(text)),
        None => slot.child(
            div()
                .size_full()
                .rounded(px(5.0))
                .border_1()
                .border_color(muted),
        ),
    }
}
