//! The dock's panels, and the workspace that arranges them.
//!
//! Two words, kept apart:
//!
//! - A **pane** is what a panel shows — [`TerminalPane`] (the emulator, the
//!   shell's pty, the screen) or [`FilesPane`] (a listing and its selection).
//!   Each lives in a crate of its own and knows nothing of the dock.
//! - A **panel** is a pane made dockable: it holds the pane, and adds what
//!   the dock and the window need — a title, focus, keys and actions, and for
//!   a terminal the loop that reads the shell's output. Both kinds implement
//!   gpui-kit's [`Panel`], which lets the dock move them between groups, stack
//!   them into tabs, and split them.
//!
//! The UI says "pane" for all of it ("file pane", "New File Pane"); a user
//! has no use for the difference. The code keeps it.
//!
//! - [`TerminalPanel`] — a terminal. Several can be open at once, each with
//!   its own child process.
//! - [`FilesPanel`] — a directory listing.
//!
//! Each panel handles its own keys on its own element, so the workspace does
//! not track which panels exist: the dock owns the docked ones, and the
//! workspace only the floating.
//!
//! The code is split by what it is about:
//!
//! - the two panels, [`terminal`] and [`files`] (each split into the parts
//!   its module names), and [`panel`] any panel of the window as one type;
//! - [`workspace`] the window holding them, with [`handlers`] the actions it
//!   handles, [`building`] building it from a layout, [`spawn`] building the
//!   panels, [`opening`] opening them and [`closing`] closing them,
//!   [`docking`] putting them in the dock and taking them out, [`dragging`]
//!   the drags that move them, [`floating`] the ones floating
//!   over the dock, [`prompts`] what it asks through the palette, [`notice`]
//!   the message in its corner, and [`messages`] its answers to `termfiles
//!   msg`;
//! - [`bar`] the bar along the window's bottom, a button for each group
//!   with an icon, and [`bar_room`] the room it takes from the groups along
//!   the bottom; [`immutable`] groups whose tabs and button stay as they
//!   are; [`editing`] the controls drawn over each group to edit the window
//!   on screen, and [`selection`] the groups chosen there to act on
//!   together;
//! - [`chrome`] the dock's look and the panels' title-bar controls,
//!   [`tab_bar`] a group's tabs, or its one pane's title,
//!   [`pane_menu`] what every pane's right-click menu ends with, [`modal`]
//!   a dialog drawn over the window, one at a time,
//!   [`groups`] the tab groups a layout names or keeps (with [`empty`]
//!   holding a kept one), [`shares`] keeping the window's proportions (and
//!   who takes focus) when a group goes, [`wide_drop`] dropping a
//!   pane beside a whole split, and [`dock_shared`] what the workspace and
//!   the dock's renderer share;
//! - [`drops`] what each kind of pane takes when it is dropped on it, and does
//!   with it;
//! - how panes go together: [`link`] following each other, [`feeds`]
//!   feeding their directory or the entry under their cursor one way,
//!   [`attach`] closing with others; [`targets`] which pane or group an
//!   action acts on;
//! - [`file_ops`] working on files (copying, dropping, trashing, renaming,
//!   making them), [`compress`] making an archive of them, [`extract`]
//!   extracting one beside it, and [`open_with`] choosing the
//!   application a file opens with; [`name_taken`] what they do when a
//!   name they would give is taken; [`file_log`] the log of what they did, which
//!   [`log_pane`] shows as a pane, and [`undo`] taking one back from it;
//! - [`leaving_archives`] letting an archive go once no pane is in it,
//!   asking first about a changed one;
//! - [`saving`] turning what is on screen back into a layout;
//! - [`preview`] a pane showing what a file holds, given it by a drop or a
//!   file pane's cursor;
//! - [`picker`] the window as a file chooser (`termfiles pick`), with
//!   [`chosen_pane`] what it has added.
//!
//! Everything here is the window's business, so the parts share their
//! internals freely: they are `pub`, which reaches no further than this crate
//! unless the `testing` feature is on. Each imports from the part an item lives
//! in.
//!
//! [`TerminalPane`]: termfiles_terminal_ui::TerminalPane
//! [`FilesPane`]: termfiles_files_ui::FilesPane
//! [`TerminalPanel`]: terminal::TerminalPanel
//! [`FilesPanel`]: files::FilesPanel
//! [`Panel`]: gpui_kit::component::dock::Panel

pub mod attach;
pub mod bar;
pub mod bar_room;
pub mod building;
pub mod chosen_pane;
pub mod chrome;
pub mod closing;
pub mod compress;
pub mod dock_shared;
pub mod docking;
pub mod dragging;
pub mod drops;
pub mod editing;
pub mod empty;
pub mod extract;
pub mod feeds;
pub mod file_log;
pub mod file_ops;
pub mod files;
pub mod floating;
pub mod groups;
pub mod handlers;
pub mod immutable;
pub mod leaving_archives;
pub mod link;
pub mod log_pane;
pub mod messages;
pub mod modal;
pub mod name_taken;
pub mod notice;
pub mod open_with;
pub mod opening;
pub mod pane_menu;
pub mod panel;
pub mod picker;
pub mod preview;
pub mod prompts;
pub mod saving;
pub mod selection;
pub mod shares;
pub mod spawn;
pub mod tab_bar;
pub mod targets;
pub mod terminal;
pub mod undo;
pub mod wide_drop;
pub mod workspace;

pub use bar::is_icon;
pub use workspace::Workspace;
