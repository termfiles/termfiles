//! What the chosen pane's core, UI and joining crate share (see AGENTS.md,
//! "How the crates are split"): what was added to be chosen, and what the
//! pane asks of it.

use std::path::PathBuf;
use std::sync::Arc;

/// What a chosen pane shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// What was added, in the order it was; `None` outside a pick of many,
    /// when nothing can be.
    pub added: Option<Arc<[PathBuf]>>,
}

/// What a chosen pane asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Take back everything added.
    Clear,
    /// Take this one back.
    Remove(PathBuf),
    /// Show this one, in the file pane last used.
    Show(PathBuf),
}
