//! Answering `termfiles msg` (see `termfiles_core::ipc`): running an action as a
//! key would, saving the layout, closing the window, saying what it is.

use gpui::{App, Context, Entity, EntityId, Window};

use super::terminal::TerminalPanel;
use super::workspace::Workspace;

impl Workspace {
    /// Answer a `termfiles msg` message (see `termfiles_core::ipc`).
    ///
    /// `action` runs an action as a key bound to it would: from wherever
    /// focus is, so a panel's action acts on the panel that has it. It is
    /// refused, rather than sent off to do nothing, when nothing there
    /// handles it. A word after the name is its `args`, written as a keymap
    /// row writes them (`{ pane = "shell" }`; see [`parse_args`]).
    ///
    /// The action runs once this is done, as gpui dispatches it; what it
    /// says went wrong (no pane of a name, a group immutable) is heard
    /// meanwhile, for [`Self::message_ran`] to reply with.
    pub fn handle_message(
        &mut self,
        message: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let words: Vec<&str> = message.iter().map(String::as_str).collect();
        if let Some(reply) = self.answer_without_window(&words, cx) {
            return reply;
        }
        match words.as_slice() {
            ["action", name] | ["action", name, _] => {
                let args = words.get(2).map(|args| parse_args(args)).transpose()?;
                let action =
                    crate::keymap::build_action(name, args.as_ref(), &**cx).map_err(|err| {
                        format!("there is no action {name:?} that a message can run ({err})")
                    })?;
                let available = match window.focused(cx) {
                    Some(focused) => window.is_action_available_in(action.as_ref(), &focused),
                    None => name.starts_with("workspace::"),
                };
                if !available {
                    return Err(format!("nothing where focus is handles {name} now"));
                }
                self.heard = Some(Vec::new());
                window.dispatch_action(action, cx);
                Ok(String::new())
            }
            ["close"] => {
                window.remove_window();
                Ok(String::new())
            }
            _ => Err(unknown(&words)),
        }
    }

    /// Answer a message that needs no window, hidden or not; `None` for
    /// another.
    fn answer_without_window(
        &mut self,
        words: &[&str],
        cx: &mut Context<Self>,
    ) -> Option<Result<String, String>> {
        Some(match words {
            ["save-layout"] => self.save_layout(cx),
            ["save-layout", name] => self.save_layout_as(name, cx),
            // From a terminal's shell, running `shell/termfiles.nu`; see
            // `link::ShellCd`.
            ["shell-ready", terminal] => self.terminal_named(terminal, cx).map(|terminal| {
                terminal.update(cx, |terminal, cx| terminal.shell_ready(cx));
                String::new()
            }),
            ["take-cd", terminal] => self.terminal_named(terminal, cx).map(|terminal| {
                let dir = terminal.update(cx, |terminal, _| terminal.take_cd());
                dir.map(|dir| dir.display().to_string()).unwrap_or_default()
            }),
            _ => return None,
        })
    }

    /// Answer a message come while the window is hidden, but for those that
    /// hide, show or close it.
    pub fn handle_message_hidden(
        &mut self,
        words: &[&str],
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        self.answer_without_window(words, cx)
            .unwrap_or_else(|| Err(refused_hidden(words)))
    }

    /// The reply to a message whose `reply` [`Self::handle_message`] gave,
    /// once what it dispatched has run: what went wrong meanwhile, if
    /// anything did, as an error.
    pub fn message_ran(&mut self, reply: Result<String, String>) -> Result<String, String> {
        match self.heard.take() {
            Some(heard) if !heard.is_empty() => Err(heard.join("\n")),
            _ => reply,
        }
    }

    /// The terminal a shell names itself by: its id, from
    /// `TERMFILES_TERMINAL`.
    fn terminal_named(&self, id: &str, cx: &App) -> Result<Entity<TerminalPanel>, String> {
        id.parse::<u64>()
            .ok()
            .and_then(|id| self.panel_view(EntityId::from(id), cx))
            .and_then(|view| view.downcast::<TerminalPanel>().ok())
            .ok_or_else(|| format!("there is no terminal {id}"))
    }
}

/// The `args` of an `action` message, as a keymap row writes them: a TOML
/// inline table, `{ pane = "shell" }`; the braces may be left out.
fn parse_args(text: &str) -> Result<toml::Table, String> {
    let text = text.trim();
    let table = if text.starts_with('{') {
        text.to_string()
    } else {
        format!("{{ {text} }}")
    };
    let mut parsed: toml::Table = toml::from_str(&format!("args = {table}"))
        .map_err(|err| format!("bad args {text:?}: {}", err.message()))?;
    match parsed.remove("args") {
        Some(toml::Value::Table(args)) => Ok(args),
        _ => Err(format!(
            "bad args {text:?}: they are a table, as `{{ pane = \"shell\" }}`"
        )),
    }
}

/// Why the message `words` is refused while there is no window.
pub fn refused_hidden(words: &[&str]) -> String {
    match words {
        ["action", ..] | ["save-layout", ..] => {
            "the window is hidden: `termfiles msg show` shows it".into()
        }
        _ => unknown(words),
    }
}

fn unknown(words: &[&str]) -> String {
    format!(
        "unknown message {:?}; the messages are `action <name> [args]`, `save-layout [name]`, \
         `hide`, `show`, `toggle`, `close` and `info`",
        words.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::parse_args;

    #[test]
    fn args_are_read_as_a_keymap_row_writes_them() {
        let table = |text: &str| toml::from_str::<toml::Table>(text).unwrap();
        assert_eq!(
            parse_args("{ pane = \"shell\" }"),
            Ok(table("pane = \"shell\""))
        );
        assert_eq!(
            parse_args("pane = \"shell\""),
            Ok(table("pane = \"shell\""))
        );
        assert_eq!(
            parse_args("pane = { shown-in = \"side\" }"),
            Ok(table("pane = { shown-in = \"side\" }"))
        );
        assert!(parse_args("pane = shell").is_err(), "a string is quoted");
        assert!(parse_args("{ pane = ").is_err());
    }
}
