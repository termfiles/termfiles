//! A directory listing as a dock panel.
//!
//! This module is the panel itself: building it, reading and watching its
//! directory, moving to another, and opening what is in it. [`actions`] is
//! what its keys and menu do, [`render`] draws it and its right-click menu,
//! and [`filter`] is its search bar.

mod actions;
mod archive;
mod filter;
mod renaming;
mod render;

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Subscription, Task, WeakEntity, Window, div,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};

use termfiles_files::{
    DirWatcher, FilesPane, FilesPaneElement, FilesStyle, Kind, Sort, SortKey, ViewOptions,
    home_dir, read_listing,
};

use crate::actions::context;
use crate::actions::files::{
    ClearSelection, Compress, Copy, Create, Cut, DeletePermanently, EnterDirectory,
    ExtendSelectionDown, ExtendSelectionUp, Extract, GoHome, GoToBottom, GoToParent, GoToTop,
    HalfPageDown, HalfPageUp, Open, OpenAsFolder, OpenWith, PageDown, PageUp, Paste, Rename,
    SelectAll, SelectNext, SelectPrevious, SortByModified, SortByName, SortBySize, ToggleHidden,
    ToggleModifiedColumn, ToggleSelected, ToggleSizeColumn, Trash,
};
use crate::layout;
use crate::settings::{Settings, Theme};

use super::chrome::docked_title_suffix;
use super::link::{Link, Member};
use super::pane_menu::pane_items;
use super::panel::{PaneKind, WindowPanel};
use super::workspace::Workspace;
use filter::SearchField;

/// One directory listing, as a dock panel.
pub struct FilesPanel {
    pub(super) pane: Entity<FilesPane>,
    pub(super) focus: FocusHandle,
    /// The panes this one is linked with, if any.
    pub(super) link: Option<Link>,
    /// The workspace holding the pane, which knows what is sent to it.
    /// Set once the workspace has made the pane; a pane made on its own (in
    /// a test) has none, and offers no split.
    pub(super) workspace: WeakEntity<Workspace>,
    /// How its layout gave where it starts (`dir`, `default-dir` or
    /// `"$args.N"`), which a saved layout gives the same way; a pane no
    /// layout started is saved with `default-dir`.
    pub(super) layout_dir: layout::PaneDir,
    /// In a hidden group, and so not drawn.
    pub(super) hidden: bool,
    /// The watch on the directory shown, once started; see
    /// [`Self::start_watching`].
    watching: Option<Watching>,
    /// The search bar's field, once the bar has been opened; see [`filter`].
    search: Option<SearchField>,
    /// The name being typed in a row, while one is (see [`renaming`]).
    renaming: Option<renaming::Renaming>,
    /// Tells the previews it feeds of each move of the cursor the user
    /// makes (see [`CursorMoved`]).
    _cursor_moves: Subscription,
}

/// How long a file pane waits after a change in its directory before it
/// reads it again, gathering the changes that come with it: a copy of many
/// files is one read, not one per file.
const SETTLE: Duration = Duration::from_millis(100);

/// A file pane's watch on its directory.
struct Watching {
    /// What the watcher tells of a change, kept to give to the next
    /// directory's watcher.
    changes: flume::Sender<()>,
    /// The watch on the directory shown: `None` where it cannot be
    /// watched (inotify's limit reached, a filesystem without it), which
    /// leaves the listing as it was read.
    watcher: Option<DirWatcher>,
    /// Rereads the listing after changes; ends with the pane.
    _reread: Task<()>,
}

impl EventEmitter<PanelEvent> for FilesPanel {}

/// Raised when a file pane moves to another directory, with where it is now.
pub struct FilesMoved(pub PathBuf);

impl EventEmitter<FilesMoved> for FilesPanel {}

/// Raised when the user moves a file pane's cursor to another entry (see
/// `FilesPane::take_hand_move`), with its path: for the previews it feeds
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
        let pane = cx.new(|cx| {
            // How a new pane shows its rows, as the settings say.
            let mut pane = FilesPane::new(cwd);
            pane.set_view_options(Settings::get(cx).files.view);
            pane.set_empty_cursor(Settings::get(cx).files.empty_cursor);
            pane
        });
        let cursor_moves = cx.observe(&pane, |_panel, pane, cx| {
            if let Some(path) = pane.update(cx, |pane, _| pane.take_hand_move()) {
                cx.emit(CursorMoved(path));
            }
        });
        Self {
            pane,
            focus: cx.focus_handle(),
            link: None,
            workspace: WeakEntity::new_invalid(),
            layout_dir: layout::PaneDir::default(),
            hidden: false,
            watching: None,
            search: None,
            renaming: None,
            _cursor_moves: cursor_moves,
        }
    }

    /// Make `change` to the listing, one the user asked for, telling the
    /// previews it feeds if it moved the cursor: it is noted by the
    /// listing and told when the listing says it changed, as a click on a
    /// row does too.
    pub(super) fn by_hand(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut FilesPane)) {
        self.pane.update(cx, |pane, cx| {
            change(pane);
            cx.notify();
        });
        cx.notify();
    }

    /// The directory now shown.
    pub(super) fn cwd(&self, cx: &App) -> PathBuf {
        self.pane.read(cx).cwd.clone()
    }

    /// The path of the entry under the cursor, if there is one.
    pub(in crate::panels) fn cursor_path(&self, cx: &App) -> Option<PathBuf> {
        self.pane
            .read(cx)
            .cursor_entry()
            .map(|entry| entry.path.clone())
    }

    /// Read the directory now shown, off the UI thread — a listing touches
    /// the filesystem, and on a network mount that stalls.
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        let dir = self.cwd(cx);
        cx.spawn(async move |this, cx| {
            let listing = cx
                .background_executor()
                .spawn({
                    let dir = dir.clone();
                    async move { read_listing(&dir) }
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                let applied = panel
                    .pane
                    .update(cx, |files, _| files.set_listing(&dir, listing));
                if applied {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Watch the directory shown, and each one the pane moves to after,
    /// rereading the listing when it changes on disk.
    ///
    /// Separate from [`Self::new`] for the same reason as a terminal's
    /// `start_pump`: the watcher is a thread of its own, whose wakeups a test
    /// scheduler refuses.
    pub(super) fn start_watching(&mut self, cx: &mut Context<Self>) {
        let (changes, heard) = flume::unbounded::<()>();
        let reread = cx.spawn(async move |this, cx| {
            while heard.recv_async().await.is_ok() {
                cx.background_executor().timer(SETTLE).await;
                heard.drain();
                if this.update(cx, |panel, cx| panel.reload(cx)).is_err() {
                    break;
                }
            }
        });
        self.watching = Some(Watching {
            changes,
            watcher: None,
            _reread: reread,
        });
        self.watch_cwd(cx);
    }

    /// Point the watch, if there is one, at the directory now shown.
    fn watch_cwd(&mut self, cx: &App) {
        let dir = self.cwd(cx);
        let Some(watching) = self.watching.as_mut() else {
            return;
        };
        // The old watch goes first, so a directory watched twice (moving
        // back to it) never is.
        watching.watcher = None;
        let changes = watching.changes.clone();
        watching.watcher = DirWatcher::new(&dir, move || {
            let _ = changes.send(());
        })
        .inspect_err(|err| log::warn!("{err}; its listing will not follow changes"))
        .ok();
    }

    /// Show `path`: a folder, entered, or a file, in its folder with the
    /// cursor on it; with `reveal`, a folder too is shown in the folder it is
    /// in.
    pub(in crate::panels) fn show_path(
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
        self.pane.update(cx, |pane, _| pane.put_cursor_on(&name));
    }

    /// Move to a directory and repopulate the list, and tell the panes linked
    /// with this one. A move to where it is already does nothing.
    pub(super) fn navigate_to(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.move_to(&dir, cx) {
            cx.emit(FilesMoved(dir));
        }
    }

    /// Move to `dir` because a linked pane went there: the same as
    /// [`Self::navigate_to`], but not passed on, since the link already is.
    pub(super) fn follow(&mut self, dir: &Path, cx: &mut Context<Self>) {
        self.move_to(dir, cx);
    }

    /// Show `dir`; whether that was a move.
    fn move_to(&mut self, dir: &Path, cx: &mut Context<Self>) -> bool {
        if self.cwd(cx) == dir {
            return false;
        }
        // In an archive's mount, the header shows the path through the archive.
        let shown = Self::shown(dir, cx);
        self.pane.update(cx, |files, _| {
            files.set_cwd(dir.to_path_buf());
            files.set_shown_path(shown);
        });
        self.forget_search();
        self.watch_cwd(cx);
        self.reload(cx);
        cx.notify();
        true
    }

    /// Act on the row under the cursor, the way Enter does.
    fn open_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, kind)) = self
            .pane
            .read(cx)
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
    pub(super) fn open_path(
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
        if crate::archives::is_archive(&path) && !picking {
            return self.enter_archive(path, PathBuf::new(), window, cx);
        }
        self.open_as_file(path, window, cx);
    }

    /// How this pane shows its rows: hidden names, order and columns.
    pub(super) fn view_options(&self, cx: &App) -> ViewOptions {
        self.pane.read(cx).view_options()
    }

    /// Show this pane's rows as `view` says.
    pub(super) fn set_view_options(&mut self, view: ViewOptions, cx: &mut Context<Self>) {
        self.pane.update(cx, |pane, _| pane.set_view_options(view));
        cx.notify();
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
    /// So it is not offered, and the title bar's × is the way to close.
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
        let locked = super::chrome::locked_group(&self.workspace, cx.entity_id(), cx);
        Some(docked_title_suffix(
            cx.entity_id(),
            locked,
            &Settings::get(cx).theme,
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
            view: layout::FilesView::differing(self.view_options(cx), Settings::get(cx).files.view),
        })
    }

    fn link(&self) -> Option<&Link> {
        self.link.as_ref()
    }

    fn member(this: &Entity<Self>) -> Option<Member> {
        Some(Member::from(this))
    }
}
