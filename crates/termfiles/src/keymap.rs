//! Which keys do what: the built-in keymap, and the user's laid over it.
//!
//! Every binding is a row of plain strings — keys, action name, context —
//! and is built through the action registry. The built-in rows are built the
//! same way as the `[[keymap]]` rows of the config file, so they are not
//! special: a user row can rebind anything a built-in one does.
//!
//! A binding only fires where its context is on the focus path. That is what
//! lets one key mean different things in different panes: Ctrl+C belongs to
//! the program in a terminal, and can mean something else in a file pane.

use std::borrow::Cow;

use gpui::{App, DummyKeyboardMapper, KeyBinding, KeyBindingContextPredicate};

use crate::actions::context;
use crate::settings::Settings;

/// One keymap row: borrowed for the built-in ones, owned for a user's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    /// A keystroke, or a space-separated sequence: `ctrl-shift-c`, `g g`.
    pub keys: Cow<'static, str>,
    /// The action's full name, as its namespace spells it: `terminal::Copy`.
    pub action: Cow<'static, str>,
    /// The key context it is bound in; see [`crate::actions::context`].
    pub context: Cow<'static, str>,
}

const fn bind(keys: &'static str, action: &'static str, context: &'static str) -> Binding {
    Binding {
        keys: Cow::Borrowed(keys),
        action: Cow::Borrowed(action),
        context: Cow::Borrowed(context),
    }
}

/// The keymap the app starts with.
pub const DEFAULT: &[Binding] = &[
    // Anywhere in the window.
    bind("ctrl-shift-t", "workspace::NewTerminal", context::WORKSPACE),
    bind("ctrl-shift-f", "workspace::NewFiles", context::WORKSPACE),
    bind(
        "ctrl-shift-p",
        "workspace::OpenCommandPalette",
        context::WORKSPACE,
    ),
    // In a terminal, every unbound key goes to the program, and plain
    // Ctrl+C, Ctrl+V and Ctrl+A are keystrokes of its own there (interrupt,
    // readline's quoted insert, start of line) — so the terminal's own
    // commands take the shifted chords, the usual convention.
    bind("ctrl-shift-c", "terminal::Copy", context::TERMINAL),
    bind("ctrl-shift-v", "terminal::Paste", context::TERMINAL),
    bind("ctrl-shift-a", "terminal::SelectAll", context::TERMINAL),
    // In a file pane.
    bind("up", "files::SelectPrevious", context::FILES),
    bind("down", "files::SelectNext", context::FILES),
    bind("enter", "files::Open", context::FILES),
    bind("backspace", "files::GoToParent", context::FILES),
    bind("home", "files::GoHome", context::FILES),
];

/// A row that could not be turned into a binding.
#[derive(Debug, PartialEq, Eq)]
pub struct KeymapError {
    pub binding: Binding,
    pub reason: String,
}

/// Build the bindings for `rows`.
///
/// A row naming an action that does not exist, or keys or a context that do
/// not parse, is reported and skipped: one bad row in a keymap should cost
/// that binding, not every other one.
pub fn load(rows: &[Binding], cx: &App) -> (Vec<KeyBinding>, Vec<KeymapError>) {
    let mut bindings = Vec::with_capacity(rows.len());
    let mut errors = Vec::new();
    for row in rows {
        match build(row, cx) {
            Ok(binding) => bindings.push(binding),
            Err(reason) => errors.push(KeymapError {
                binding: row.clone(),
                reason,
            }),
        }
    }
    (bindings, errors)
}

fn build(row: &Binding, cx: &App) -> Result<KeyBinding, String> {
    let action = cx
        .build_action(&row.action, None)
        .map_err(|err| format!("unknown action: {err}"))?;
    let context = KeyBindingContextPredicate::parse(&row.context)
        .map_err(|err| format!("bad context: {err}"))?;
    KeyBinding::load(
        &row.keys,
        action,
        Some(context.into()),
        false,
        None,
        &DummyKeyboardMapper,
    )
    .map_err(|err| format!("bad keys: {err}"))
}

/// Install the built-in keymap, then the user's `[[keymap]]` rows over it:
/// bound later, a user row wins on the same keys in the same context. Rows
/// that fail are logged; see [`load`].
pub fn install(cx: &mut App) {
    let rows: Vec<Binding> = DEFAULT
        .iter()
        .chain(&Settings::get(cx).keymap)
        .cloned()
        .collect();
    let (bindings, errors) = load(&rows, cx);
    for error in errors {
        log::error!(
            "keymap: `{}` → `{}` in {}: {}",
            error.binding.keys,
            error.binding.action,
            error.binding.context,
            error.reason
        );
    }
    cx.bind_keys(bindings);
}

#[cfg(test)]
mod tests {
    use super::{Binding, DEFAULT, bind, load};
    use gpui::TestAppContext;
    use std::collections::HashSet;

    /// Every built-in row names a real action, in keys and a context that
    /// parse. A typo in an action name would otherwise only show up as a key
    /// that silently does nothing.
    #[gpui::test]
    fn the_default_keymap_loads_cleanly(cx: &mut TestAppContext) {
        let (bindings, errors) = cx.update(|cx| load(DEFAULT, cx));
        assert_eq!(errors, Vec::new());
        assert_eq!(bindings.len(), DEFAULT.len());
    }

    /// No two built-in rows claim the same keys in the same context: the
    /// later would silently win, and the earlier would never fire.
    #[test]
    fn no_two_default_bindings_collide() {
        let mut seen = HashSet::new();
        for row in DEFAULT {
            assert!(
                seen.insert((&row.keys, &row.context)),
                "`{}` is bound twice in {}",
                row.keys,
                row.context
            );
        }
    }

    /// Whatever the keymap binds has a name in the command palette, except
    /// opening the palette itself; and every name there is a real action.
    /// This is what keeps a new action from being left out of the palette.
    #[gpui::test]
    fn every_bound_action_is_a_command(cx: &mut TestAppContext) {
        use crate::actions::COMMANDS;

        for row in DEFAULT {
            if row.action == "workspace::OpenCommandPalette" {
                continue;
            }
            assert!(
                COMMANDS.iter().any(|command| command.action == row.action),
                "`{}` is bound but has no entry in actions::COMMANDS",
                row.action
            );
        }
        for command in COMMANDS {
            assert!(
                cx.update(|cx| cx.build_action(command.action, None))
                    .is_ok(),
                "`{}` in actions::COMMANDS is not an action",
                command.action
            );
        }
        let mut seen = HashSet::new();
        for command in COMMANDS {
            assert!(
                seen.insert(command.action),
                "`{}` is listed twice",
                command.action
            );
        }
    }

    /// A bad row costs only itself.
    #[gpui::test]
    fn a_bad_row_is_reported_and_the_rest_still_load(cx: &mut TestAppContext) {
        let rows: &[Binding] = &[
            bind("ctrl-shift-c", "terminal::Copy", "Terminal"),
            bind("ctrl-shift-x", "terminal::NoSuchAction", "Terminal"),
        ];
        let (bindings, errors) = cx.update(|cx| load(rows, cx));
        assert_eq!(bindings.len(), 1);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].binding.action, "terminal::NoSuchAction");
    }
}
