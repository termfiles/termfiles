//! Starting a shell with termfiles' script (see the core's `shells`), as
//! a terminal pane is given it.

use std::ffi::OsString;

/// The key that makes a shell running its script ask for a waiting directory:
/// F17 (`CSI 34 ~`), which each script binds. Nothing types it by accident.
pub const CD_KEY: &str = "\x1b[34~";

/// How to start a program: its arguments, and the environment variables it
/// needs beyond what it inherits.
#[derive(Clone, Debug, Default)]
pub struct Start {
    pub args: Vec<String>,
    pub env: Vec<(&'static str, OsString)>,
}
