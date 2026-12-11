//! A terminal's shell and the directories it moves to: telling its links
//! and the panes it feeds its directory when it moves, and asking it to move for a
//! linked pane, once its prompt can take the request (see [`ShellCd`]).

use super::*;

#[cfg(test)]
thread_local! {
    /// Set by a test with a real shell, before its terminals are made: their
    /// read loops are not started, as the pty's reader thread waking one is
    /// what gpui's test scheduler counts as nondeterminism. The test reads
    /// them itself ([`TerminalPanel::read_by_hand`]). Each gpui test runs on
    /// a thread of its own.
    pub(in crate::panels) static READ_BY_HAND: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

impl TerminalPanel {
    /// Report the shell's move to a new directory, if it has moved since this
    /// last looked; the workspace decides who hears it (a link, the panes it
    /// feeds). Runs after each chunk of output: a `cd` is followed by a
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

    /// For a test with a real shell, whose read loop is not started (see
    /// [`READ_BY_HAND`]): take in what the shell has written so far, as the
    /// loop would, noticing a move. Whether anything came.
    #[cfg(test)]
    pub(in crate::panels) fn read_by_hand(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(output) = self.pane.read(cx).output() else {
            return false;
        };
        let mut any = false;
        while let Ok(chunk) = output.try_recv() {
            self.pane.update(cx, |terminal, _| terminal.feed(&chunk));
            any = true;
        }
        if any {
            self.pane.update(cx, |terminal, _| {
                terminal.pump();
            });
            self.notice_move(cx);
            self.offer_cd(cx);
        }
        any
    }

    /// Where the terminal last saw its shell, as [`Self::notice_move`] did.
    #[cfg(test)]
    pub(in crate::panels) fn noticed_cwd(&self) -> Option<&Path> {
        self.last_cwd.as_deref()
    }

    /// Ask the shell to change to `dir`, unless it is there already: at once
    /// if it is at its prompt, else as it comes back to it. A shell not up
    /// yet is asked once it says it runs the script, as a pane sent a start
    /// path does before its shell has started; one that never reports that
    /// is never asked. See [`ShellCd`].
    pub(in crate::panels) fn request_cd(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let here = self.pane.read(cx).cwd();
        if here.as_deref() == Some(dir) {
            // Back where the shell is before it took the move that came
            // first: that one is no longer wanted.
            self.shell_cd.give_up();
            return;
        }
        self.shell_cd.pending = Some(dir.to_path_buf());
        self.shell_cd.offered = false;
        self.offer_cd(cx);
    }

    /// Offer the waiting move, if there is one: by the file the shell's next
    /// prompt looks for, and, if its line editor is reading keys, by the key
    /// too, once. Run as a move comes, as the shell says it takes part, and
    /// after each chunk of output, which is how a prompt drawn just after
    /// the shell looked for the file is seen.
    pub(super) fn offer_cd(&mut self, cx: &mut Context<Self>) {
        if !self.shell_cd.takes_part || self.shell_cd.pending.is_none() {
            return;
        }
        self.shell_cd.mark_waiting();
        if !self.shell_cd.offered && self.pane.read(cx).at_prompt() {
            self.shell_cd.offered = true;
            self.pane
                .update(cx, |pane, _| pane.type_text(crate::shells::CD_KEY));
        }
    }

    /// Where the shell has been asked to go and has not yet: a program it
    /// runs holds the request until the prompt is back. Nothing until the
    /// shell has said it runs the script, as one that does not never goes.
    pub(in crate::panels) fn pending_cd(&self) -> Option<PathBuf> {
        self.shell_cd
            .takes_part
            .then(|| self.shell_cd.pending.clone())
            .flatten()
    }

    /// The shell has said it runs the script, so moves can be asked of it,
    /// the one that came before it was up first.
    pub(in crate::panels) fn shell_ready(&mut self, cx: &mut Context<Self>) {
        self.shell_cd.takes_part = true;
        self.offer_cd(cx);
    }

    /// The shell asks where to go: the waiting move, if there is one. Held
    /// until the shell has said it runs the script.
    pub(in crate::panels) fn take_cd(&mut self) -> Option<PathBuf> {
        if !self.shell_cd.takes_part {
            return None;
        }
        self.shell_cd.unmark();
        self.shell_cd.offered = false;
        let dir = self.shell_cd.pending.take();
        self.shell_cd.taken.clone_from(&dir);
        dir
    }
}
