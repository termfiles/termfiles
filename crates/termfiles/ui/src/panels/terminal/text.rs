//! Text in and out of a terminal: copying its selection or the last
//! command's output, saving an output as a file, selecting it all, pasting, and typing the paths of
//! files dropped on it.

use super::*;

impl TerminalPanel {
    /// Put the selected text on the clipboard. Nothing selected, nothing
    /// copied: the clipboard keeps what it had.
    pub fn copy(&mut self, _: &Copy, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.pane.read(cx).selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Put the output of the last command on the clipboard: the one
    /// running, or else the one before the prompt. With no output to copy,
    /// the clipboard keeps what it had.
    pub fn copy_last_output(
        &mut self,
        _: &CopyLastOutput,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = self.pane.read(cx).last_output() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Put the output of the command at a row on the clipboard, all of it.
    pub fn copy_output(
        &mut self,
        action: &CopyOutput,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = self.pane.read(cx).output_at(action.0) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Save the output of the last command, the one `copy_last_output`
    /// copies, as a file.
    pub fn save_last_output(
        &mut self,
        _: &SaveLastOutput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_save(None, window, cx);
    }

    /// Save the output of the command at a row, all of it, as a file.
    pub fn save_output(
        &mut self,
        action: &SaveOutput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ask_save(Some(action.0), window, cx);
    }

    /// Have the workspace ask where to save the output at `row`, or with `None`
    /// the last one. It is followed from now on, so that nothing of it is lost
    /// as the path is typed.
    fn ask_save(&self, row: Option<u16>, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.pane.read(cx).cwd();
        let dir = cwd
            .or_else(|| self.start_dir.clone())
            .or_else(home_dir)
            .unwrap_or_else(|| PathBuf::from("/"));
        let output = self.follow_output(row, cx);
        let (workspace, panel) = (self.workspace.clone(), cx.weak_entity());
        // It may read this panel, which is being updated now.
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| match output {
                Some(output) => workspace.ask_save_output(output, panel, dir, window, cx),
                None => {
                    let why = "There is no command's output to save";
                    let _ = workspace.show_notice(Err(why.into()), cx);
                }
            });
        });
    }

    /// The row at `position`, where the menu opens, if a command's output is
    /// in it, for Copy Output and Save Output As….
    pub fn output_row(&self, position: gpui::Point<Pixels>, cx: &App) -> Option<u16> {
        let row = self.pointer_at(position, cx)?.row;
        self.pane.read(cx).output_at(row)?;
        Some(row)
    }

    /// Select the scrollback and the screen. Like a selection made with the
    /// mouse, it also becomes the primary selection.
    pub fn select_all(&mut self, _: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        self.pane
            .update(cx, |terminal, cx| terminal.send(Command::SelectAll, cx));
        if let Some(text) = self.pane.read(cx).selected_text() {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
        cx.notify();
    }

    /// Files dropped on the terminal: type their paths at the prompt, each
    /// quoted and followed by a space. Typed as a paste, so nothing runs
    /// until Enter; and the terminal takes focus, for the rest of the
    /// command.
    ///
    /// Quoted for the program in the foreground, not the shell this pane
    /// started: bash run from nushell gets bash's quoting, and a program
    /// that is no shell termfiles knows (vim, ssh) gets POSIX quoting. Only
    /// when the foreground cannot be read is it the started shell's.
    pub fn type_paths(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.pane.read(cx);
        if paths.is_empty() || !pane.is_running() {
            return;
        }
        let program = pane
            .foreground_program()
            .map_or_else(|| self.shell.clone(), |p| p.display().to_string());
        let text = crate::work::Core::get(cx).ask(|answer| {
            termfiles_protocol::work::Command::TypedPaths {
                program,
                paths: paths.to_vec(),
                answer,
            }
        });
        self.pane.update(cx, |terminal, cx| {
            terminal.send(Command::Paste(text.to_string()), cx)
        });
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Paste the clipboard's text into the child; as [`termfiles_terminal_protocol::Command::Paste`].
    pub fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if self.paste_to_search(&text, window, cx) {
            return;
        }
        if text.is_empty() || !self.pane.read(cx).is_running() {
            return;
        }
        self.pane.update(cx, |terminal, cx| {
            terminal.send(Command::Paste(text.to_string()), cx)
        });
        cx.notify();
    }
}
