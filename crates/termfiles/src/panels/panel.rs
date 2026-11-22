//! The panels the window holds, docked or floating, as one type.
//!
//! The dock hands out a panel as an `AnyView`, and most of what the workspace
//! asks of one depends on its kind. [`Panel`] does that downcast once, so the
//! rest asks the panel itself.
//!
//! A panel, not a pane: in this code a pane is what a panel shows
//! (`TerminalPane`, `FilesPane`; see `super`), though the UI says "pane" for
//! both.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AnyView, App, Entity, EntityId, FocusHandle, Focusable};
use gpui_kit::component::dock::{BasePanelView, panel_handle};

use termfiles_files::home_dir;

use super::empty::EmptyPanel;
use super::files::FilesPanel;
use super::link::Member;
use super::terminal::TerminalPanel;

/// The kinds of panel a user opens (a terminal pane, a file pane, as the UI
/// says).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PanelKind {
    Terminal,
    Files,
}

/// A panel in the window, docked or floating.
#[derive(Clone)]
pub(super) enum Panel {
    Terminal(Entity<TerminalPanel>),
    Files(Entity<FilesPanel>),
    /// What a kept group holds while it has no tabs: a panel only to the
    /// dock (see [`super::empty`]).
    Empty(Entity<EmptyPanel>),
}

impl Panel {
    /// The panel `view` is, if it is one of termfiles'.
    pub(super) fn of(view: AnyView) -> Option<Self> {
        let view = match view.downcast::<TerminalPanel>() {
            Ok(terminal) => return Some(Self::Terminal(terminal)),
            Err(view) => view,
        };
        let view = match view.downcast::<FilesPanel>() {
            Ok(files) => return Some(Self::Files(files)),
            Err(view) => view,
        };
        view.downcast::<EmptyPanel>().ok().map(Self::Empty)
    }

    pub(super) fn id(&self) -> EntityId {
        match self {
            Self::Terminal(terminal) => terminal.entity_id(),
            Self::Files(files) => files.entity_id(),
            Self::Empty(empty) => empty.entity_id(),
        }
    }

    /// The handle the dock keeps the panel by.
    pub(super) fn handle(&self) -> Arc<dyn BasePanelView> {
        match self {
            Self::Terminal(terminal) => panel_handle(terminal.clone()),
            Self::Files(files) => panel_handle(files.clone()),
            Self::Empty(empty) => panel_handle(empty.clone()),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        matches!(self, Self::Empty(_))
    }

    /// What gives the panel the keyboard.
    pub(super) fn focus(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Terminal(terminal) => terminal.read(cx).focus_handle(cx),
            Self::Files(files) => files.read(cx).focus_handle(cx),
            Self::Empty(empty) => empty.read(cx).focus_handle(cx),
        }
    }

    /// Whether the panel is in a hidden group.
    pub(super) fn hidden(&self, cx: &App) -> bool {
        match self {
            Self::Terminal(terminal) => terminal.read(cx).hidden,
            Self::Files(files) => files.read(cx).hidden,
            Self::Empty(empty) => empty.read(cx).hidden,
        }
    }

    /// Mark the panel hidden or shown, which the dock asks it before drawing
    /// its group.
    pub(super) fn set_hidden(&self, hidden: bool, cx: &mut App) {
        match self {
            Self::Terminal(terminal) => terminal.update(cx, |terminal, cx| {
                terminal.hidden = hidden;
                cx.notify();
            }),
            Self::Files(files) => files.update(cx, |files, cx| {
                files.hidden = hidden;
                cx.notify();
            }),
            Self::Empty(empty) => empty.update(cx, |empty, cx| {
                empty.hidden = hidden;
                cx.notify();
            }),
        }
    }

    /// The panel as a link member, for the kinds that follow directories.
    pub(super) fn member(&self) -> Option<Member> {
        match self {
            Self::Terminal(terminal) => Some(Member::from(terminal)),
            Self::Files(files) => Some(Member::from(files)),
            Self::Empty(_) => None,
        }
    }

    /// Where the panel is: see [`Member::dir`].
    pub(super) fn dir(&self, cx: &App) -> Option<PathBuf> {
        self.member()?.dir(cx)
    }

    /// The panel as a list of panes names it: its kind, its title for a
    /// terminal, and where it is.
    pub(super) fn description(&self, cx: &App) -> String {
        let kind = match self {
            Self::Terminal(terminal) => format!("Terminal “{}”", terminal.read(cx).label(cx)),
            Self::Files(_) => "File pane".to_string(),
            Self::Empty(_) => "Pane".to_string(),
        };
        match self.dir(cx) {
            Some(dir) => format!("{kind} in {}", home_relative(&dir)),
            None => kind,
        }
    }
}

/// `dir`, with the home directory spelled `~`.
fn home_relative(dir: &Path) -> String {
    match home_dir().and_then(|home| dir.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => dir.display().to_string(),
    }
}
