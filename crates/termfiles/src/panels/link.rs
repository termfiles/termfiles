//! Linking a terminal and a file pane, so each follows the other's directory.
//!
//! A link is made by opening one pane from the other (its right-click menu),
//! and lasts until either closes. Each panel of a pair holds a [`Link`] to the
//! other; the workspace, which hears both panels' moves, passes each move on.
//!
//! A file pane is told where to go directly. A shell cannot be: its directory
//! is its own, and only it can change it. So the shell is asked, through
//! `termfiles msg`, by a script in its configuration; [`ShellCd`] has the
//! protocol. Nothing is written to disk: a request waits in the terminal's
//! panel, and goes with it.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, Entity, EntityId, Task, WeakEntity};

use super::files::FilesPanel;
use super::terminal::TerminalPanel;

/// One end of a link: the panel at the other end, and the number both ends
/// show in their titles, so a pair can be told from another pair.
pub(super) struct Link<T> {
    pub(super) id: u32,
    pub(super) with: WeakEntity<T>,
}

impl<T: 'static> Link<T> {
    /// The panel at the other end, while it is open.
    pub(super) fn other(&self) -> Option<Entity<T>> {
        self.with.upgrade()
    }
}

/// The title marker for a panel's link, if it has a live one: `⇄1`.
pub(super) fn link_marker<T: 'static>(link: Option<&Link<T>>) -> Option<String> {
    let link = link?;
    link.other().map(|_| format!("⇄{}", link.id))
}

/// Link `terminal` and `files`, replacing any link either had.
pub(super) fn link(terminal: &Entity<TerminalPanel>, files: &Entity<FilesPanel>, cx: &mut App) {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    terminal.update(cx, |terminal, cx| {
        terminal.link = Some(Link {
            id,
            with: files.downgrade(),
        });
        cx.notify();
    });
    files.update(cx, |files, cx| {
        files.link = Some(Link {
            id,
            with: terminal.downgrade(),
        });
        cx.notify();
    });
}

/// A terminal's side of asking its shell to change directory.
///
/// The protocol, which the scripts in `shell/` implement (see [`crate::shells`]):
///
/// - The shell is started with `TERMFILES_BIN` (this termfiles' executable),
///   `TERMFILES_TO` (its pid, for `msg --to`) and `TERMFILES_TERMINAL` (the
///   terminal's id).
/// - Once started, it sends `shell-ready <terminal>`. Until it does, nothing
///   is asked of it: a shell without the script would not know what to do.
/// - A move for it waits here ([`Self::pending`]). As soon as the shell's line
///   editor is reading keys — at once, or when the program it is running ends
///   — termfiles sends [`crate::shells::CD_KEY`], which the shell binds to sending
///   `take-cd <terminal>`; the reply is the directory, and the shell changes
///   there. A key in the middle of a line leaves what is typed alone.
#[derive(Default)]
pub(super) struct ShellCd {
    /// The shell has said it runs the script.
    pub(super) takes_part: bool,
    /// Where the shell is to go, until it asks; a later move replaces it.
    pub(super) pending: Option<PathBuf>,
    /// Sends the key once the shell is at its prompt; replaced by each move,
    /// and dropped when the shell takes the directory.
    pub(super) waiter: Option<Task<()>>,
}

impl ShellCd {
    /// The environment to start `terminal`'s shell with. Empty when there is
    /// no way for the shell to reach this termfiles: without a runtime
    /// directory there is no socket, and without the executable's path no
    /// way to run `msg`.
    pub(super) fn env(terminal: EntityId) -> Vec<(&'static str, OsString)> {
        let (Some(_), Ok(bin)) = (crate::ipc::socket_dir(), std::env::current_exe()) else {
            return Vec::new();
        };
        vec![
            ("TERMFILES_BIN", bin.into_os_string()),
            ("TERMFILES_TO", std::process::id().to_string().into()),
            ("TERMFILES_TERMINAL", terminal.as_u64().to_string().into()),
        ]
    }
}
