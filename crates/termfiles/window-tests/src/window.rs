//! The window's tests, through the UI's `testing` feature: a file to each part of the window they try, with
//! what several share (setting the app up, a terminal in a window, a
//! workspace from a layout, a scratch directory, finding a file pane) in
//! [`support`]. Each file starts from `use super::*`, which brings the
//! imports here and everything [`support`] has.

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
use termfiles_terminal_ui::CellMetrics;
use termfiles_ui::actions::terminal::{Copy, SelectAll};
use termfiles_ui::actions::workspace::{ClosePanel, FloatPanel, PaneTarget};
use termfiles_ui::panels::dock::chrome::{
    HOST_DRAG_SESSION, dock_area, docked_title_suffix, drop_indicator_visible,
    floating_title_suffix,
};
use termfiles_ui::panels::dock::floating::FloatingPanel;
use termfiles_ui::panels::dock::shared::DockShared;
use termfiles_ui::panels::dock::shares::Shares;
use termfiles_ui::panels::dock::{DropLanding, active_panel_of, insert_panel, tab_groups};
use termfiles_ui::panels::dragging::escape_lets_go;
use termfiles_ui::panels::files::FilesPanel;
use termfiles_ui::panels::saving::Saving;
use termfiles_ui::panels::terminal::{TerminalMoved, TerminalPanel, grid_for, shell_label};
use termfiles_ui::panels::workspace::Workspace;
use termfiles_ui::settings::Theme;

mod scratch;
mod support;
mod test_programs;
use support::*;

mod address;
mod chrome;
mod dock;
mod floating;
mod hyperlinks;
mod terminal;

mod keymap;

mod file_table;

mod file_columns;
mod file_grid;

mod settings;

mod layouts;

mod palette;

mod links;

mod attachments;

mod feed_map;
mod feeds;

mod kept_groups;

mod hidden_groups;

mod file_drops;

mod confirming;

mod compressing;
mod hiding;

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

/// Esc cancelling a drag: a file, a tab, a floating pane.
mod cancelled_drags;

/// The room the bar takes, from the groups along the bottom.
mod bar_room;
/// A tab that holds groups of its own.
mod combined;
mod tab_bar;

mod editing;
/// The places pane, and what a click in it feeds.
mod places;
/// The preview pane, and what reaches it.
mod preview;
mod saving_output;
mod searching_terminal;
mod selection;
