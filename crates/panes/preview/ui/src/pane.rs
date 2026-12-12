//! A preview as the UI holds it: what it shows, as the core last said, and
//! the way to ask the core for more.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::Context;
use termfiles_preview_protocol::{Command, Content, State};

/// Hands a command to the preview's core, returning what is shown after it.
pub type SendCommand = Rc<dyn Fn(Command) -> State>;

pub struct PreviewPane {
    state: State,
    send: SendCommand,
}

impl PreviewPane {
    /// An empty preview, asking its core through `send`.
    pub fn new(send: SendCommand) -> Self {
        Self {
            state: State::default(),
            send,
        }
    }

    /// The path shown, if any.
    pub fn shown(&self) -> Option<&Path> {
        self.state.path()
    }

    /// What is shown of it, once read.
    pub fn content(&self) -> Option<&Content> {
        self.state.content()
    }

    /// Show `path`. The path shown already is left as it is, so a pane
    /// sending the same path again reads nothing again; what is read last
    /// is what is shown, however the reads finish.
    pub fn show(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.state = (self.send)(Command::Show(path));
        cx.notify();
    }

    /// Show `state`, which the core has come to without being asked: a
    /// read finished.
    pub fn apply(&mut self, state: State, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
    }
}
