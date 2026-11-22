//! Answering `termfiles msg` (see [`crate::ipc`]): running an action as a
//! key would, saving the layout, closing the window, saying what it is.

use gpui::{App, Context, Entity, EntityId, Window};

use super::terminal::TerminalPanel;
use super::workspace::Workspace;

impl Workspace {
    /// Answer a `termfiles msg` message (see [`crate::ipc`]).
    ///
    /// `action` runs an action as a key bound to it would: from wherever the
    /// keyboard is, so a panel's action acts on the panel that has it. It is
    /// refused, rather than sent off to do nothing, when nothing there
    /// handles it.
    pub fn handle_message(
        &mut self,
        message: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        let words: Vec<&str> = message.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["action", name] => {
                let action = cx
                    .build_action(name, None)
                    .map_err(|_| format!("there is no action {name:?} that a message can run"))?;
                let available = match window.focused(cx) {
                    Some(focused) => window.is_action_available_in(action.as_ref(), &focused),
                    None => name.starts_with("workspace::"),
                };
                if !available {
                    return Err(format!("nothing where the keyboard is handles {name} now"));
                }
                window.dispatch_action(action, cx);
                Ok(String::new())
            }
            ["save-layout"] => self.save_layout(cx),
            ["save-layout", name] => self.save_layout_as(name, cx),
            ["close"] => {
                window.remove_window();
                Ok(String::new())
            }
            // From a terminal's shell, running `shell/termfiles.nu`; see
            // `link::ShellCd`.
            ["shell-ready", terminal] => {
                let terminal = self.terminal_named(terminal, cx)?;
                terminal.update(cx, |terminal, _| terminal.shell_ready());
                Ok(String::new())
            }
            ["take-cd", terminal] => {
                let terminal = self.terminal_named(terminal, cx)?;
                let dir = terminal.update(cx, |terminal, _| terminal.take_cd());
                Ok(dir.map(|dir| dir.display().to_string()).unwrap_or_default())
            }
            _ => Err(format!(
                "unknown message {:?}; the messages are `action <name>`, \
                 `save-layout [name]`, `close` and `info`",
                message.join(" ")
            )),
        }
    }

    /// The terminal a shell names itself by: its id, from
    /// `TERMFILES_TERMINAL`.
    pub(super) fn terminal_named(
        &self,
        id: &str,
        cx: &App,
    ) -> Result<Entity<TerminalPanel>, String> {
        id.parse::<u64>()
            .ok()
            .and_then(|id| self.panel_view(EntityId::from(id), cx))
            .and_then(|view| view.downcast::<TerminalPanel>().ok())
            .ok_or_else(|| format!("there is no terminal {id}"))
    }
}
