//! A directory listing as a dock panel.
//!
//! This module is the panel itself: building it, reading and watching its
//! directory, moving to another, and opening what is in it. [`actions`] is
//! what its keys and menu do, [`render`] draws it and its right-click menu,
//! [`filter`] is its search bar, and [`address`] the bar over it that says
//! where the pane is, with [`folders`] the lists it opens. [`previewing`] is
//! the preview in its last column.

mod actions;
pub mod address;
pub mod archive;
mod filter;
mod folders;
mod previewing;
mod renaming;
pub mod render;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Subscription,
    WeakEntity, Window, div,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use std::path::{Path, PathBuf};

use termfiles_files_protocol::{Arrangement, Command, Kind, Sort, SortKey, Step, ViewOptions};
use termfiles_files_ui::{FilesPane, FilesPaneElement, FilesStyle, home_dir};

use crate::actions::context;
use crate::actions::files::{
    ClearSelection, Compress, Copy, Create, Cut, DeletePermanently, EnterDirectory,
    ExtendSelectionDown, ExtendSelectionLeft, ExtendSelectionRight, ExtendSelectionUp, Extract,
    GoHome, GoToBottom, GoToParent, GoToTop, HalfPageDown, HalfPageUp, Open, OpenAsFolder,
    OpenInPreview, OpenWith, PageDown, PageUp, Paste, Rename, SelectAll, SelectLeft, SelectNext,
    SelectPrevious, SelectRight, SortByModified, SortByName, SortBySize, ToggleColumns, ToggleGrid,
    ToggleHidden, ToggleModifiedColumn, TogglePreviewColumn, ToggleSelected, ToggleSizeColumn,
    Trash,
};
use crate::layout;
use crate::settings::Theme;

use super::dock::chrome::docked_title_suffix;
use super::link::{Link, Member};
use super::pane_menu::pane_items;
use super::panel::{PaneKind, WindowPanel};
use super::workspace::Workspace;
use filter::SearchField;

/// One directory listing, as a dock panel.
pub struct FilesPanel {
    pub pane: Entity<FilesPane>,
    pub focus: FocusHandle,
    /// The panes this one is linked with, if any.
    pub link: Option<Link>,
    /// The workspace holding the pane, which knows what is sent to it.
    /// Set once the workspace has made the pane; a pane made on its own (in
    /// a test) has none, and offers no split.
    pub workspace: WeakEntity<Workspace>,
    /// How its layout gave where it starts (`dir`, `default-dir` or
    /// `"$args.N"`), which a saved layout gives the same way; a pane no
    /// layout started is saved with `default-dir`.
    pub layout_dir: layout::PaneDir,
    /// In a hidden group, and so not drawn.
    pub hidden: bool,
    /// The search bar's field, once the bar has been opened; see [`filter`].
    search: Option<SearchField>,
    /// The name being typed in a row, while one is (see [`renaming`]).
    renaming: Option<renaming::Renaming>,
    /// The preview of the file under the cursor, once there has been one (see
    /// [`previewing`]).
    preview: Option<previewing::Previewing>,
    /// What the address bar keeps: see [`address`].
    address: address::Address,
    /// Tells the previews it feeds of each move of the cursor the user
    /// makes (see [`CursorMoved`]).
    _cursor_moves: Subscription,
    /// Drawing again as the listing changes: it is drawn as part of this
    /// panel, and a listing read comes in after the command that asked for
    /// it.
    _redraws: Subscription,
}

impl EventEmitter<PanelEvent> for FilesPanel {}

/// Raised when a file pane moves to another directory, with where it is now.
pub struct FilesMoved(pub PathBuf);

impl FilesPanel {
    /// Close what closes as focus leaves it: a name being typed is set, a path
    /// being typed is dropped, and so is a list of folders to go to.
    pub fn leave_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_list(cx);
        self.finish_rename(true, window, cx);
        self.stop_editing_path(window, cx);
    }
}

impl EventEmitter<FilesMoved> for FilesPanel {}

/// Raised when the user moves a file pane's cursor to another entry, with
/// its path: for the previews it feeds
/// the entry under its cursor (see [`super::feeds`]).
pub struct CursorMoved(pub PathBuf);

impl EventEmitter<CursorMoved> for FilesPanel {}

impl Focusable for FilesPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FilesPanel {
    pub fn new(cwd: PathBuf, cx: &mut Context<Self>) -> Self {
        // How a new pane shows its rows, as the settings say.
        let settings = &crate::settings::get(cx).files;
        let make = crate::pane_makers::PaneMakers::get(cx).files;
        let view = settings.allowed_view(settings.view);
        let pane = make(cwd, view, settings.empty_cursor, cx);
        let cursor_moves = cx.subscribe(
            &pane,
            |_panel, _pane, termfiles_files_ui::CursorMoved(path), cx| {
                cx.emit(CursorMoved(path.clone()));
            },
        );
        let redraws = cx.observe(&pane, |panel, _, cx| {
            panel.sync_preview(cx);
            cx.notify();
        });
        Self {
            pane,
            focus: cx.focus_handle(),
            link: None,
            workspace: WeakEntity::new_invalid(),
            layout_dir: layout::PaneDir::at_home(home_dir().as_deref()),
            hidden: false,
            search: None,
            renaming: None,
            preview: None,
            address: address::Address::default(),
            _cursor_moves: cursor_moves,
            _redraws: redraws,
        }
    }

    /// Have the listing do `command`, and draw what it changed.
    pub fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        self.pane.update(cx, |pane, cx| pane.send(command, cx));
        cx.notify();
    }

    /// The directory now shown.
    pub fn cwd(&self, cx: &App) -> PathBuf {
        self.pane.read(cx).state().cwd.clone()
    }

    /// The path of the entry under the cursor, if there is one.
    pub fn cursor_path(&self, cx: &App) -> Option<PathBuf> {
        self.pane
            .read(cx)
            .state()
            .cursor_entry()
            .map(|entry| entry.path.clone())
    }

    /// Read the directory now shown again.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.send(Command::Reload, cx);
    }

    /// Follow the directory shown, and each one the pane moves to after,
    /// as it changes on disk.
    ///
    /// Separate from [`Self::new`] for the same reason as a terminal's
    /// `start_pump`: the watcher is a thread of its own, whose wakeups a test
    /// scheduler refuses.
    pub fn start_watching(&mut self, cx: &mut Context<Self>) {
        self.send(Command::Watch, cx);
    }

    /// Show `path`: a folder, entered, or a file, in its folder with the
    /// cursor on it; with `reveal`, a folder too is shown in the folder it is
    /// in.
    pub fn show_path(
        &mut self,
        path: &Path,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path.is_dir() && !reveal {
            return self.go_to(path.to_path_buf(), window, cx);
        }
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        self.go_to(dir.to_path_buf(), window, cx);
        let name = name.to_string_lossy().into_owned();
        self.send(Command::PutCursorOn(name), cx);
    }

    /// Show `path`, dropped here to be looked at: into a folder, onto a file in
    /// its folder. The pane takes focus, to go on from there.
    pub fn go_to_dropped(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if !path.exists() {
            let why = format!("there is no file or folder at {}", path.display());
            let workspace = self.workspace.clone();
            cx.defer(move |cx| {
                let _ = workspace.update(cx, |workspace, cx| workspace.show_notice(Err(why), cx));
            });
            return;
        }
        self.focus.focus(window, cx);
        self.show_path(path, false, window, cx);
    }

    /// Move to a directory and repopulate the list, and tell the panes linked
    /// with this one. A move to where it is already does nothing.
    pub fn navigate_to(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.move_to(&dir, cx) {
            cx.emit(FilesMoved(dir));
        }
    }

    /// Move to `dir` because a linked pane went there: the same as
    /// [`Self::navigate_to`], but not passed on, since the link already is.
    pub fn follow(&mut self, dir: &Path, cx: &mut Context<Self>) {
        self.move_to(dir, cx);
    }

    /// Show `dir`; whether that was a move.
    fn move_to(&mut self, dir: &Path, cx: &mut Context<Self>) -> bool {
        if self.cwd(cx) == dir {
            return false;
        }
        // In an archive's mount, the header shows the path through the archive.
        let shown = Self::shown(dir, cx);
        self.send(
            Command::GoTo {
                dir: dir.to_path_buf(),
                shown,
            },
            cx,
        );
        self.forget_search();
        self.close_list(cx);
        true
    }

    /// Act on the row under the cursor, the way Enter does.
    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, kind)) = self
            .pane
            .read(cx)
            .state()
            .cursor_entry()
            .map(|entry| (entry.path.clone(), entry.kind))
        else {
            return;
        };
        self.open_path(path, kind, window, cx);
    }

    /// Open what is at `path`: go into a directory or an archive (see
    /// [`archive`]), or open a file as the workspace does (see
    /// [`Workspace::open_file`]): with the opener (`[files] opener`, the
    /// desktop's application for it by default), or in a terminal pane for
    /// an application that runs in one. Why a file could not be opened shows
    /// as a notice.
    pub fn open_path(
        &mut self,
        path: PathBuf,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if kind.is_dir() {
            return self.navigate_to(path, cx);
        }
        // An archive opens as a folder, unless files are being chosen,
        // when it is one.
        let picking = self
            .workspace
            .upgrade()
            .is_some_and(|workspace| workspace.read(cx).picks_files());
        let is_archive = crate::work::Core::get(cx)
            .ask(|answer| termfiles_protocol::work::Command::IsArchive(path.clone(), answer));
        if is_archive && !picking {
            return self.enter_archive(path, PathBuf::new(), window, cx);
        }
        self.open_as_file(path, window, cx);
    }

    /// Go to `dir`, whose column was clicked, and to `entry` in it if its row was.
    fn go_to_column(&mut self, dir: &Path, entry: Option<&str>, cx: &mut Context<Self>) {
        self.navigate_to(dir.to_path_buf(), cx);
        if let Some(name) = entry {
            self.send(Command::PickNamed(name.to_owned()), cx);
        }
    }

    /// How this pane shows its rows: as a list, a grid or columns, hidden names,
    /// order and columns.
    pub fn view_options(&self, cx: &App) -> ViewOptions {
        self.pane.read(cx).state().view_options()
    }

    /// Whether this pane shows a grid.
    pub fn is_grid(&self, cx: &App) -> bool {
        self.view_options(cx).arrangement == Arrangement::Grid
    }

    /// Show this pane's rows as `view` says, but a grid as a list while vim's
    /// keys are on, whoever asks (a layout, say).
    pub fn set_view_options(&mut self, view: ViewOptions, cx: &mut Context<Self>) {
        let view = crate::settings::get(cx).files.allowed_view(view);
        self.send(Command::SetViewOptions(view), cx);
    }
}

impl BasePanel for FilesPanel {
    fn panel_name(&self) -> &'static str {
        "files"
    }

    /// A pane in a hidden group is not drawn, and its group gives up its
    /// place; see `Workspace::set_group_hidden`.
    fn visible(&self, _cx: &App) -> bool {
        !self.hidden
    }

    /// The dock's own close (its tab's ×, its group menu) would close the
    /// panel behind the workspace's back, past what a close has to do: keep
    /// the window's proportions, and keep a kept group from going with it.
    /// So it is not offered, and the × termfiles puts in its tab is the way to close.
    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl ComponentPanel for FilesPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity_id();
        let title = match self.link.as_ref().and_then(|link| link.marker(me)) {
            Some(marker) => format!("files {marker}"),
            None => "files".to_string(),
        };
        div().child(title)
    }

    fn title_suffix(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let locked = super::dock::chrome::locked_group(&self.workspace, cx.entity_id(), cx);
        Some(docked_title_suffix(
            cx.entity_id(),
            locked,
            &crate::settings::get(cx).theme,
        ))
    }
}

impl WindowPanel for FilesPanel {
    fn hidden(&self) -> bool {
        self.hidden
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    fn kind_label(&self, _cx: &App) -> String {
        "File pane".to_string()
    }

    fn floating_title(&self, _cx: &App) -> String {
        "files".to_string()
    }

    fn layout_pane(&self, cx: &App) -> Option<layout::Pane> {
        Some(layout::Pane::Files {
            // Through the archive, for a mount: the next start mounts it again.
            dir: self.layout_dir.moved_to(Self::shown(&self.cwd(cx), cx)),
            // What differs from `[files]`, which says the rest.
            view: layout::FilesView::differing(
                self.view_options(cx),
                crate::settings::get(cx).files.view,
            ),
        })
    }

    fn link(&self) -> Option<&Link> {
        self.link.as_ref()
    }

    fn member(this: &Entity<Self>) -> Option<Member> {
        Some(Member::from(this))
    }
}
