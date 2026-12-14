//! A file pane as the UI holds it: what it shows, as the core last said,
//! where its list is scrolled, and the way to ask the core for more.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{Context, EventEmitter, ScrollStrategy, UniformListScrollHandle};
use termfiles_files_protocol::{Command, State, Update};

use crate::view::{LIST_PADDING, ROW_HEIGHT};

/// Hands a command to the pane's core, returning what it changed.
pub type SendCommand = Rc<dyn Fn(Command) -> Update>;

/// Raised when the user moves the cursor to another entry, with its path:
/// for the previews a pane feeds the entry under its cursor.
pub struct CursorMoved(pub PathBuf);

pub struct FilesPane {
    state: State,
    send: SendCommand,
    /// Where the list is scrolled: only seen, so the core never hears of
    /// it.
    pub scroll: UniformListScrollHandle,
}

impl EventEmitter<CursorMoved> for FilesPane {}

impl FilesPane {
    /// A pane showing `state`, asking its core through `send`.
    pub fn new(state: State, send: SendCommand) -> Self {
        Self {
            state,
            send,
            scroll: UniformListScrollHandle::new(),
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
        self.state = update.state;
        if update.scroll_to_cursor
            && let Some(place) = self.state.place_of_cursor()
        {
            self.scroll.scroll_to_item(place, ScrollStrategy::Center);
        }
        if let Some(path) = update.moved_by_hand {
            cx.emit(CursorMoved(path));
        }
        cx.notify();
    }

    /// How many rows the list shows at once, as last drawn; 10 before it
    /// has been. What a page up or down moves by.
    pub fn page_rows(&self) -> usize {
        let height = f32::from(self.scroll.0.borrow().base_handle.bounds().size.height);
        let rows = ((height - 2.0 * LIST_PADDING) / ROW_HEIGHT).floor() as usize;
        if rows == 0 { 10 } else { rows }
    }
}
