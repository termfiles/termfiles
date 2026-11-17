//! The command palette: every command that works where the keyboard is, by
//! name, with the key it is bound to.
//!
//! The palette is gpui-component's `Command`, but its items do not carry
//! their actions. That component dispatches a chosen action from where the
//! keyboard is — its own search field — and a pane's actions (`terminal::Copy`,
//! `files::Open`) are handled on that pane, which is not on that path. So the
//! palette remembers the element that had the keyboard when it opened, and
//! running a command gives the keyboard back to it first and dispatches from
//! there: the command acts on the pane it was asked for from.
//!
//! The list is decided when the palette opens: a command is offered if
//! something on the path to that element handles it, so a terminal's
//! commands appear when a terminal had the keyboard and not otherwise.

use gpui::prelude::*;
use gpui::{Action, App, Entity, FocusHandle, IntoElement, SharedString, Window, div, px, rgb};
use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::kbd::Kbd;

use crate::actions::COMMANDS;
use crate::settings::Theme;

/// The palette while it is open.
pub struct Palette {
    state: Entity<CommandState>,
    /// What had the keyboard when the palette opened, and gets it back.
    target: Option<FocusHandle>,
    entries: Vec<Entry>,
}

struct Entry {
    title: &'static str,
    action: Box<dyn Action>,
    /// The key bound to it where it will run.
    key: Option<Kbd>,
}

impl Palette {
    /// Open over whatever has the keyboard now, and take the keyboard.
    pub fn open(window: &mut Window, cx: &mut App) -> Self {
        let target = window.focused(cx);
        let entries = COMMANDS
            .iter()
            .filter_map(|command| {
                let action = cx.build_action(command.action, None).ok()?;
                let available = match &target {
                    Some(target) => window.is_action_available_in(action.as_ref(), target),
                    // Nothing has the keyboard: only the window's own
                    // commands can mean anything.
                    None => command.action.starts_with("workspace::"),
                };
                available.then(|| Entry {
                    title: command.title,
                    key: target.as_ref().and_then(|target| {
                        Kbd::binding_for_action_in(action.as_ref(), target, window)
                    }),
                    action,
                })
            })
            .collect();
        let state = cx.new(|cx| CommandState::new(window, cx));
        state.update(cx, |state, cx| state.focus(window, cx));
        Self {
            state,
            target,
            entries,
        }
    }

    /// The titles offered, in order.
    #[cfg(test)]
    pub fn titles(&self) -> Vec<&'static str> {
        self.entries.iter().map(|entry| entry.title).collect()
    }

    /// Give the keyboard back to what had it before the palette opened.
    pub fn restore_focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(target) = &self.target {
            target.focus(window, cx);
        }
    }

    /// Close and run the command in `row`, from the element it was asked for
    /// from. The palette is consumed: it is gone before the command runs.
    pub fn run(self, row: usize, window: &mut Window, cx: &mut App) {
        let Some(entry) = self.entries.get(row) else {
            return;
        };
        let action = entry.action.boxed_clone();
        self.restore_focus(window, cx);
        // Deferred by gpui to after this dispatch, by which time the focus
        // above is in place, so the action starts from the target's element.
        window.dispatch_action(action, cx);
    }

    /// The palette's box. `confirm` gets the chosen row, `cancel` is Escape
    /// on an empty query; both are the workspace's to act on.
    pub fn render<Confirm, Cancel>(
        &self,
        theme: &Theme,
        confirm: Confirm,
        cancel: Cancel,
    ) -> impl IntoElement + use<Confirm, Cancel>
    where
        Confirm: Fn(usize, &mut Window, &mut App) + 'static,
        Cancel: Fn(&mut Window, &mut App) + 'static,
    {
        let items = self.entries.iter().map(|entry| {
            let title = SharedString::from(entry.title);
            let key = entry.key.clone();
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
                        .child(title.clone())
                        .children(key.clone())
                })
        });
        let command = Command::new(&self.state)
            .items(items)
            .placeholder("Run a command")
            .bordered(false)
            .on_confirm(move |path, window, cx| confirm(path.row, window, cx))
            .on_cancel(cancel);
        div()
            .w(px(560.0))
            .rounded(px(8.0))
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
