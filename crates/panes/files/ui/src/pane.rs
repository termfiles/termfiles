//! A file pane as the UI holds it: what it shows, as the core last said,
//! where its list is scrolled, and the way to ask the core for more.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{Context, EventEmitter, UniformListScrollHandle};
use termfiles_files_protocol::{Arrangement, Command, State, Update};

use crate::viewport::Viewport;

/// Hands a command to the pane's core, returning what it changed.
pub type SendCommand = Rc<dyn Fn(Command) -> Update>;

/// Raised when the user moves the cursor to another entry, with its path:
/// for the previews a pane feeds the entry under its cursor.
pub struct CursorMoved(pub PathBuf);

pub struct FilesPane {
    state: State,
    send: SendCommand,
    /// What is in view: only seen, so the core never hears of it.
    pub(crate) viewport: Viewport,
}

impl EventEmitter<CursorMoved> for FilesPane {}

impl FilesPane {
    /// A pane showing `state`, asking its core through `send`.
    pub fn new(state: State, send: SendCommand) -> Self {
        Self {
            state,
            send,
            viewport: Viewport::default(),
        }
    }

    /// What is shown.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// Have the core do `command`, and show what it changed.
    pub fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        let update = (self.send)(command);
        self.apply(update, cx);
    }

    /// Show what the core changed: by a command, or by a read finishing.
    pub fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        // A directory moved to starts at its top, until its cursor, if it has
        // one, is scrolled to. In columns, it stays as it was scrolled beside the
        // one left.
        let state = update.state;
        if self.state.cwd != state.cwd {
            if state.view.arrangement == Arrangement::Columns {
                let viewport = &mut self.viewport;
                viewport
                    .columns
                    .go(&mut viewport.scroll, &self.state, &state);
            } else {
                self.viewport.to_top();
            }
        }
        if self.state.view.arrangement != state.view.arrangement {
            self.viewport.columns.start();
        } else if self.state.view.preview != state.view.preview {
            // The last column is wider, or narrower.
            self.viewport.columns.reveal();
        }
        self.viewport.columns.show(&state.levels);
        self.state = state;
        if update.scroll_to_cursor {
            self.viewport.reveal_cursor();
        }
        if let Some(path) = update.moved_by_hand {
            cx.emit(CursorMoved(path));
        }
        cx.notify();
    }

    /// Where the listing is scrolled.
    pub fn scroll(&self) -> &UniformListScrollHandle {
        &self.viewport.scroll
    }

    /// How many entries are side by side, as last drawn: 1 in a list.
    pub fn across(&self) -> usize {
        self.viewport.across()
    }

    /// How many lines of them (rows, in a list) show at once, as last
    /// drawn: what a page up or down moves by.
    pub fn page_lines(&self) -> usize {
        self.viewport.page_lines()
    }
}
