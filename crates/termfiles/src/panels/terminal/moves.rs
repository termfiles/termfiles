//! A terminal's shell and the directories it moves to: telling its links
//! and the panes it sends to when it moves, and asking it to move for a
//! linked pane, once its prompt can take the request (see [`ShellCd`]).

use super::*;

/// How often a waiting directory change checks whether the shell is back at
/// its prompt.
const PROMPT_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

impl TerminalPanel {
    /// Report the shell's move to a new directory, if it has moved since this
    /// last looked; the workspace decides who hears it (a link, the panes it
    /// sends to). Runs after each chunk of output: a `cd` is followed by a
    /// prompt, which is output. A move another pane asked for is not
    /// reported as one (whoever sent it is there already), only as
    /// [`TerminalArrived`].
    pub(super) fn notice_move(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.pane.read(cx).cwd() else {
            return;
        };
        if self.last_cwd.as_ref() == Some(&cwd) {
            return;
        }
        let from = self.last_cwd.replace(cwd.clone());
        if self.shell_cd.taken.as_ref() == Some(&cwd) {
            self.shell_cd.taken = None;
            cx.emit(TerminalArrived);
            return;
        }
        // Up from the top of an archive: on to where the archive is, which
        // is where the panes it moves are told it went.
        let meant = from
            .as_deref()
            .and_then(|from| crate::archives::Archives::get(cx)?.meant_by(from, &cwd));
        if let Some(meant) = meant
            && self.shell_cd.takes_part
            && Settings::get(cx).terminal.cd_up_to_archive_dir
        {
            self.request_cd(&meant, cx);
            cx.emit(TerminalMoved(meant));
            return;
        }
        cx.emit(TerminalMoved(cwd));
    }

    /// Ask the shell to change to `dir`, unless it is there already or does
    /// not run the script: as soon as it is at its prompt, which is at once
    /// unless a program is running. See [`ShellCd`].
    pub(in crate::panels) fn request_cd(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let here = self.pane.read(cx).cwd();
        if here.as_deref() == Some(dir) {
            return;
        }
        if !self.shell_cd.takes_part {
            return;
        }
        self.shell_cd.pending = Some(dir.to_path_buf());
        self.shell_cd.waiter = Some(cx.spawn(async move |this, cx| {
            loop {
                let done = this.update(cx, |panel, cx| panel.offer_cd(cx));
                if !matches!(done, Ok(false)) {
                    break;
                }
                cx.background_executor().timer(PROMPT_POLL_INTERVAL).await;
            }
        }));
    }

    /// Send the shell the key that has it ask for its directory, once its
    /// line editor is reading keys; whether there is nothing left to wait
    /// for. Polled, since nothing says when a program has ended.
    fn offer_cd(&mut self, cx: &mut Context<Self>) -> bool {
        if self.shell_cd.pending.is_none() {
            return true;
        }
        if !self.pane.read(cx).at_prompt() {
            return false;
        }
        self.pane
            .update(cx, |pane, _| pane.type_text(crate::shells::CD_KEY));
        true
    }

    /// Where the shell has been asked to go and has not yet: a program it
    /// runs holds the request until the prompt is back.
    pub(in crate::panels) fn pending_cd(&self) -> Option<PathBuf> {
        self.shell_cd.pending.clone()
    }

    /// The shell has said it runs the script, so moves can be asked of it.
    pub(in crate::panels) fn shell_ready(&mut self) {
        self.shell_cd.takes_part = true;
    }

    /// The shell asks where to go: the waiting move, if there is one.
    pub(in crate::panels) fn take_cd(&mut self) -> Option<PathBuf> {
        self.shell_cd.waiter = None;
        let dir = self.shell_cd.pending.take();
        self.shell_cd.taken.clone_from(&dir);
        dir
    }
}
