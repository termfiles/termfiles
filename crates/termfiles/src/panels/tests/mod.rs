//! The panels' tests, a file to each part of the window they try, with
//! what several share (setting the app up, a terminal in a window, a
//! workspace from a layout, a scratch directory, finding a file pane) in
//! [`support`]. Each file starts from `use super::*`, which brings the
//! imports here and everything [`support`] has.

use super::chrome::{
    HOST_DRAG_SESSION, dock_area, docked_title_suffix, drop_indicator_visible,
    floating_title_suffix,
};
use super::dock_shared::DockShared;
use super::docking::{DropLanding, active_panel_of, insert_panel, tab_groups};
use super::dragging::escape_lets_go;
use super::files::FilesPanel;
use super::floating::FloatingPanel;
use super::saving::Saving;
use super::shares::Shares;
use super::terminal::{TerminalMoved, TerminalPanel, grid_for, shell_label};
use super::workspace::Workspace;
use crate::actions::terminal::{Copy, SelectAll};
use crate::actions::workspace::{ClosePanel, FloatPanel, PaneTarget};
use crate::settings::Theme;
use gpui::{
    App, AppContext, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Modifiers, MouseButton, ParentElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use gpui_kit::base::Placement;
use gpui_kit::component::dock::{
    BasePanel, DockArea, DockLayout, DockPlacement, InsertTarget, NodeId, PaneRef,
    Panel as ComponentPanel, PanelEvent, PanelId, panel_handle,
};
use std::path::{Path, PathBuf};
use termfiles_terminal::metrics::CellMetrics;

mod support;
use support::*;

mod chrome;
mod dock;
mod floating;
mod terminal;

mod keymap;

mod file_table;

mod settings;

mod layouts;

mod palette;

mod links;

mod attachments;

mod sends;

mod kept_groups;

mod hidden_groups;

mod file_drops;

mod confirming;

mod compressing;

mod name_taken;

mod bar;

mod immutable;

mod file_log;

mod archives;

mod watching;

mod palette_backdrop;

mod closing_focus;

mod targets;

mod log_pane;

mod undo;

mod picker;

/// Esc letting go of a drag: a file, a tab, a floating pane.
mod cancelled_drags;

/// The room the bar takes, from the groups along the bottom.
mod bar_room;

mod editing;
/// The preview pane, and what reaches it.
mod preview;
mod selection;
