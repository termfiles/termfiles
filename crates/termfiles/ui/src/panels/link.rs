//! Linking panes, so each follows the others' directory.
//!
//! A link is a group of any number of panes, terminals and file panes alike.
//! A pane joins another's by being opened from it, or chosen for it among
//! those open (Link With…), and leaves it by closing, or Unlink.
//! Each member holds the same [`Link`]; the workspace, which hears every
//! pane's moves, hands a move to [`Link::pass_on`].
//!
//! Only a move a pane makes itself is passed on. A pane moved by its link
//! does not report it, so a move reaches each member once and nothing echoes
//! back: a terminal following a stale move, for example, would otherwise
//! pull the group back to where it was.
//!
//! A file pane is told where to go directly. A shell cannot be: its directory
//! is its own, and only it can change it. So the shell is asked, through
//! `termfiles msg`, by a script in its configuration; [`ShellCd`] has the
//! protocol. Where to go is never written to disk: a request waits in the
//! terminal's panel, and goes with it; at most an empty file in the
//! runtime directory says that one waits.

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, Context, Entity, EntityId, WeakEntity};
use termfiles_protocol::work::Command;

use crate::work::Core;

use super::files::FilesPanel;
use super::terminal::TerminalPanel;
use super::workspace::Workspace;

/// A pane that can be linked.
#[derive(Clone)]
pub enum Member {
    Terminal(WeakEntity<TerminalPanel>),
    Files(WeakEntity<FilesPanel>),
}

impl Member {
    pub fn id(&self) -> EntityId {
        match self {
            Self::Terminal(terminal) => terminal.entity_id(),
            Self::Files(files) => files.entity_id(),
        }
    }

    fn is_open(&self) -> bool {
        match self {
            Self::Terminal(terminal) => terminal.upgrade().is_some(),
            Self::Files(files) => files.upgrade().is_some(),
        }
    }

    /// The member's link, if it is open and has one.
    fn link(&self, cx: &App) -> Option<Link> {
        match self {
            Self::Terminal(terminal) => terminal.upgrade()?.read(cx).link.clone(),
            Self::Files(files) => files.upgrade()?.read(cx).link.clone(),
        }
    }

    /// Which link the member is in, while it has another open member.
    pub fn link_id(&self, cx: &App) -> Option<u32> {
        let link = self.link(cx)?;
        link.is_live(self.id()).then_some(link.id)
    }

    /// Give the member `link`, or none, and redraw it, since its title shows it.
    fn set_link(&self, link: Option<Link>, cx: &mut App) {
        match self {
            Self::Terminal(terminal) => {
                let _ = terminal.update(cx, |terminal, cx| {
                    terminal.link = link;
                    cx.notify();
                });
            }
            Self::Files(files) => {
                let _ = files.update(cx, |files, cx| {
                    files.link = link;
                    cx.notify();
                });
            }
        }
    }

    /// Where the member is now: a file pane's directory, or a terminal's
    /// shell's (where it started, when that cannot be read).
    pub fn dir(&self, cx: &App) -> Option<PathBuf> {
        match self {
            Self::Terminal(terminal) => {
                let terminal = terminal.upgrade()?;
                let terminal = terminal.read(cx);
                terminal
                    .pane
                    .read(cx)
                    .cwd()
                    .or_else(|| terminal.start_dir.clone())
            }
            Self::Files(files) => Some(files.upgrade()?.read(cx).cwd(cx)),
        }
    }

    /// Where the pane is going: for a terminal asked to move and still
    /// waiting for its shell to take it (a program is running), there; for
    /// any other, where it is ([`Self::dir`]). What a pane hands on, to the
    /// panes it feeds or a new one, so that they do not go back to where
    /// it is about to leave.
    pub fn heading(&self, cx: &App) -> Option<PathBuf> {
        if let Self::Terminal(terminal) = self
            && let Some(pending) = terminal.upgrade()?.read(cx).pending_cd()
        {
            return Some(pending);
        }
        self.dir(cx)
    }

    /// Move the member to `dir`, as following another pane: a terminal's
    /// shell is asked to, and neither passes the move on.
    pub fn follow(&self, dir: &Path, cx: &mut App) {
        match self {
            Self::Terminal(terminal) => {
                let _ = terminal.update(cx, |terminal, cx| terminal.request_cd(dir, cx));
            }
            Self::Files(files) => {
                let _ = files.update(cx, |files, cx| files.follow(dir, cx));
            }
        }
    }

    fn notify(&self, cx: &mut App) {
        match self {
            Self::Terminal(terminal) => {
                let _ = terminal.update(cx, |_, cx| cx.notify());
            }
            Self::Files(files) => {
                let _ = files.update(cx, |_, cx| cx.notify());
            }
        }
    }
}

impl From<&Entity<TerminalPanel>> for Member {
    fn from(terminal: &Entity<TerminalPanel>) -> Self {
        Self::Terminal(terminal.downgrade())
    }
}

impl From<&Entity<FilesPanel>> for Member {
    fn from(files: &Entity<FilesPanel>) -> Self {
        Self::Files(files.downgrade())
    }
}

/// A group of linked panes, shared by its members: the number their titles
/// show, so one group can be told from another, and who is in it. A member
/// that has closed is dropped the next time the group is looked at.
#[derive(Clone)]
pub struct Link {
    pub id: u32,
    members: Rc<RefCell<Vec<Member>>>,
}

impl Link {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            members: Rc::default(),
        }
    }

    /// The open members other than `me`.
    fn others(&self, me: EntityId) -> Vec<Member> {
        let mut members = self.members.borrow_mut();
        members.retain(Member::is_open);
        members
            .iter()
            .filter(|member| member.id() != me)
            .cloned()
            .collect()
    }

    /// Whether `me` has another open member to follow.
    pub fn is_live(&self, me: EntityId) -> bool {
        !self.others(me).is_empty()
    }

    /// The title marker for `me`, while the group has another open member:
    /// `⇄1`.
    pub fn marker(&self, me: EntityId) -> Option<String> {
        self.is_live(me).then(|| format!("⇄{}", self.id))
    }

    /// `from` moved to `dir` itself: every other member follows.
    pub fn pass_on(&self, from: EntityId, dir: &Path, cx: &mut App) {
        for member in self.others(from) {
            member.follow(dir, cx);
        }
    }
}

/// Put `joining` in `with`'s group, starting one if `with` has none. It leaves
/// the group it was in.
pub fn join(with: Member, joining: Member, cx: &mut App) {
    let link = with.link(cx).unwrap_or_else(|| {
        let link = Link::new();
        link.members.borrow_mut().push(with.clone());
        with.set_link(Some(link.clone()), cx);
        link
    });
    leave(&joining, cx);
    link.members.borrow_mut().push(joining.clone());
    joining.set_link(Some(link.clone()), cx);
    // The others' titles gain the marker if they had nobody to follow.
    for member in link.others(joining.id()) {
        member.notify(cx);
    }
}

/// Take `leaving` out of its group, if it is in one.
fn leave(leaving: &Member, cx: &mut App) {
    let Some(link) = leaving.link(cx) else {
        return;
    };
    let left = link.others(leaving.id());
    link.members.replace(left.clone());
    leaving.set_link(None, cx);
    // One left alone loses the marker.
    for member in left {
        member.notify(cx);
    }
}

impl Workspace {
    /// Link the pane `other` with `pane`: it joins `pane`'s link and goes where
    /// that is. In that link already, it leaves it.
    pub fn toggle_link(&mut self, pane: EntityId, other: EntityId, cx: &mut Context<Self>) {
        let member = |id| self.panel(id, cx).and_then(|panel| panel.member());
        // Either may have closed since it was offered.
        let (Some(with), Some(joining)) = (member(pane), member(other)) else {
            return;
        };
        let link = joining.link_id(cx);
        if link.is_some() && link == with.link_id(cx) {
            leave(&joining, cx);
            return;
        }
        join(with.clone(), joining.clone(), cx);
        if let Some(dir) = with.heading(cx) {
            joining.follow(&dir, cx);
        }
        // It may have left an archive no pane is in any more.
        self.release_archives(cx);
    }

    /// Take the pane `pane` out of its link.
    pub fn unlink(&mut self, pane: EntityId, cx: &mut Context<Self>) {
        let member = self.panel(pane, cx).and_then(|panel| panel.member());
        match member.filter(|member| member.link_id(cx).is_some()) {
            Some(member) => leave(&member, cx),
            None => {
                let _ = self.show_notice(Err("the pane is not linked".into()), cx);
            }
        }
    }
}

/// A terminal's side of asking its shell to change directory.
///
/// The protocol, which the scripts in `shell/` implement (see `termfiles_core::shells`):
///
/// - The shell is started with `TERMFILES_BIN` (this termfiles' executable),
///   `TERMFILES_TO` (its pid, for `msg --to`), `TERMFILES_TERMINAL` (the
///   terminal's id) and `TERMFILES_CD_WAITING` (the path of the file that
///   says a move waits for it).
/// - Once started, it sends `shell-ready <terminal>`. Until it does, nothing
///   is asked of it: a shell without the script would not know what to do.
///   A move that comes before then waits, and is asked once it is sent.
/// - A move for it waits here ([`Self::pending`]), and the shell asks for it
///   with `take-cd <terminal>`; the reply is the directory, and the shell
///   changes there. Asking takes the move, and the file below, away.
/// - While a move waits, the file `TERMFILES_CD_WAITING` is there, and the
///   shell asks from a hook that runs before each prompt and looks for it:
///   so a move that comes while a program runs is taken as the shell comes
///   back to its prompt, and no prompt starts a process when nothing waits.
/// - If its line editor is reading keys, termfiles also sends
///   [`termfiles_protocol::shells::CD_KEY`], which the shell binds to asking, so it need
///   not wait for a prompt. A key in the middle of a line leaves what is
///   typed alone. This is looked at as the move comes and after each chunk
///   of output, which catches a prompt drawn just after its hook ran.
pub struct ShellCd {
    /// The shell has said it runs the script.
    pub takes_part: bool,
    /// Where the shell is to go, until it asks; a later move replaces it.
    pub pending: Option<PathBuf>,
    /// The waiting move was asked for on this terminal itself (a link in it
    /// clicked), not by a pane it follows: so the panes that follow it are
    /// told once it is made, as of a `cd` typed.
    pub own: bool,
    /// The key has been sent for the move waiting, which is not sent twice.
    pub offered: bool,
    /// The file that says a move waits (see the protocol), where there is a
    /// runtime directory for it.
    marker: Option<PathBuf>,
    /// The file is there.
    marked: bool,
    /// Where the shell last went when asked, until the terminal sees it
    /// there: that move followed the link, so it is not passed on. Not set
    /// for a move of its own ([`Self::own`]).
    pub taken: Option<PathBuf>,
    /// The app's core, which makes the file and takes it away.
    core: Core,
}

impl ShellCd {
    /// For the terminal `terminal`.
    pub fn new(terminal: EntityId, cx: &App) -> Self {
        let core = Core::get(cx);
        Self {
            takes_part: false,
            pending: None,
            own: false,
            offered: false,
            marker: core.ask(|answer| Command::CdMarker(terminal.as_u64(), answer)),
            marked: false,
            taken: None,
            core,
        }
    }

    /// The environment to start `terminal`'s shell with. Empty when there is
    /// no way for the shell to reach this termfiles: without a runtime
    /// directory there is no socket, and without the executable's path no
    /// way to run `msg`.
    pub fn env(&self, terminal: EntityId) -> Vec<(&'static str, OsString)> {
        let (Some(marker), Ok(bin)) = (&self.marker, std::env::current_exe()) else {
            return Vec::new();
        };
        vec![
            ("TERMFILES_BIN", bin.into_os_string()),
            ("TERMFILES_TO", std::process::id().to_string().into()),
            ("TERMFILES_TERMINAL", terminal.as_u64().to_string().into()),
            ("TERMFILES_CD_WAITING", marker.clone().into_os_string()),
        ]
    }

    /// Say to the shell that a move waits for its next prompt.
    pub fn mark_waiting(&mut self) {
        if let Some(marker) = &self.marker
            && !self.marked
        {
            self.marked = self
                .core
                .ask(|answer| Command::Mark(marker.clone(), answer));
        }
    }

    /// Drop the move waiting, if any: the shell is to stay where it is. A
    /// key already sent finds nothing to take.
    pub fn give_up(&mut self) {
        self.pending = None;
        self.offered = false;
        self.unmark();
    }

    /// Say no move waits any more.
    pub fn unmark(&mut self) {
        if let Some(marker) = &self.marker
            && std::mem::take(&mut self.marked)
        {
            self.core.tell(Command::Unmark(marker.clone()));
        }
    }
}

impl Drop for ShellCd {
    fn drop(&mut self) {
        self.unmark();
    }
}
