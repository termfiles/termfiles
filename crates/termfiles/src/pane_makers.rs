//! Making a pane: a file pane, a terminal, a preview. Each is made with its
//! core and connected to it by the pane's own joining crate, which the
//! app's UI may not use (see AGENTS.md, "How the crates are split"); so the
//! app's joining crate registers the functions that make them here, and the
//! UI makes its panes through them.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use gpui::{App, Entity, Global};
use termfiles_files::{FilesPane, ViewOptions};
use termfiles_preview::PreviewPane;
use termfiles_terminal::{Size, TerminalPane};

/// Makes a file pane on a directory, showing its rows as the view options
/// say, the cursor allowed on no row with `true`.
pub type MakeFiles = fn(PathBuf, ViewOptions, bool, &mut App) -> Entity<FilesPane>;

/// Starts a program (with its arguments, in a directory, with more
/// environment variables) in a terminal pane of a size.
pub type MakeTerminal = fn(
    &str,
    &[String],
    Option<&Path>,
    &[(&str, &OsStr)],
    Size,
    &mut App,
) -> anyhow::Result<Entity<TerminalPane>>;

/// Makes a preview pane, showing nothing yet.
pub type MakePreview = fn(&mut App) -> Entity<PreviewPane>;

/// The functions that make each kind of pane.
#[derive(Clone, Copy)]
pub struct PaneMakers {
    pub files: MakeFiles,
    pub terminal: MakeTerminal,
    pub preview: MakePreview,
}

impl Global for PaneMakers {}

impl PaneMakers {
    /// The makers registered.
    pub fn get(cx: &App) -> Self {
        *cx.try_global::<Self>()
            .expect("the pane makers are registered before a window opens")
    }

    /// Register `self` as the way panes are made.
    pub fn register(self, cx: &mut App) {
        cx.set_global(self);
    }
}
