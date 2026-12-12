//! A keymap's rows, as the config file and a layout give them; the UI
//! binds them (see AGENTS.md, "Where things are").

use std::borrow::Cow;

/// One keymap row: borrowed for the built-in ones, owned for a user's.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    /// A keystroke, or a space-separated sequence: `ctrl-shift-c`, `g g`.
    pub keys: Cow<'static, str>,
    /// The action's full name, as its namespace spells it: `terminal::Copy`.
    /// Unused when the row has `steps`.
    pub action: Cow<'static, str>,
    /// The key context it is bound in.
    pub context: Cow<'static, str>,
    /// What the action is given, for the ones that take something: the
    /// tab group of `workspace::NewTerminalIn`, `NewFilesIn` and
    /// `ToggleGroup`, or the pane or group one acts on in place of the one
    /// with focus.
    pub args: Option<toml::Table>,
    /// The actions a row with `actions = [...]` runs in place of `action`,
    /// one after another; empty for a row of one action.
    pub steps: Vec<StepRow>,
}

/// One of a row's `actions`: an action and its args, as a row has them, and
/// the condition it runs on, written as a row's `context` is.
#[derive(Clone, Debug, PartialEq)]
pub struct StepRow {
    pub action: String,
    pub args: Option<toml::Table>,
    pub context: Option<String>,
}

impl Binding {
    /// What the row runs, for a message: its action, or its steps' in order.
    pub fn runs(&self) -> String {
        if self.steps.is_empty() {
            return self.action.to_string();
        }
        let steps: Vec<&str> = self.steps.iter().map(|step| step.action.as_str()).collect();
        steps.join(", then ")
    }
}
