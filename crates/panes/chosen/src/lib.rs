//! The chosen pane, made (see AGENTS.md, "How the crates are split").
//!
//! What was added ([`Added`]) is kept by the file chooser that adds to it,
//! which may be shown in more than one pane; so a pane is made with the
//! way to ask that chooser, and is shown what it has as that changes.

use gpui::{App, AppContext as _, Entity};

pub use termfiles_chosen_core::Added;
pub use termfiles_chosen_protocol::{Command, State};
pub use termfiles_chosen_ui::{ChosenPane, ChosenStyle, SendCommand};

/// A chosen pane, asking through `send`.
pub fn new_chosen(send: SendCommand, cx: &mut App) -> Entity<ChosenPane> {
    cx.new(|_| ChosenPane::new(send))
}
