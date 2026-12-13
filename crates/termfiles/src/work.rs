//! The app's core as the UI asks it (see `termfiles_protocol::work`): a
//! function the joining crate installs, which hands a command to the core.
//! A quick command is asked on the UI thread; a blocking one is handed over
//! from gpui's background executor, with a [`Core`] taken out first.

use std::sync::Arc;

use gpui::{App, Global};
use termfiles_protocol::work::{Answer, Command};

/// Hands a command to the app's core, from any thread.
pub type SendCommand = Arc<dyn Fn(Command) + Send + Sync>;

/// The way to the app's core.
#[derive(Clone)]
pub struct Core(SendCommand);

impl Global for Core {}

impl Core {
    pub fn new(send: SendCommand) -> Self {
        Self(send)
    }

    /// The way installed.
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>()
            .expect("the app's core is installed before a window opens")
            .clone()
    }

    /// Install `self` as the way to the app's core.
    pub fn install(self, cx: &mut App) {
        cx.set_global(self);
    }

    /// Ask what `command` answers.
    pub fn ask<T>(&self, command: impl FnOnce(Answer<T>) -> Command) -> T {
        let (answer, answered) = Answer::new();
        (self.0)(command(answer));
        answered
            .recv()
            .expect("the app's core answers each command")
    }

    /// Have the core do `command`, which answers nothing.
    pub fn tell(&self, command: Command) {
        (self.0)(command);
    }
}
