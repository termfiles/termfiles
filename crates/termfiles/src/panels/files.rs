//! A directory listing as a dock panel.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    Task, WeakEntity, Window, div,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};

use termfiles_files::{
    Columns, DirWatcher, FilesPane, FilesPaneElement, FilesStyle, Kind, Sort, SortKey, ViewOptions,
    home_dir, read_listing,
};

use crate::actions::context;
use crate::actions::files::{
    ClearSelection, Copy, Create, Cut, DeleteForGood, EnterDirectory, ExtendSelectionDown,
    ExtendSelectionUp, GoHome, GoToBottom, GoToParent, GoToTop, HalfPageDown, HalfPageUp, Open,
    OpenWith, PageDown, PageUp, Paste, Rename, SelectAll, SelectNext, SelectPrevious,
    SortByModified, SortByName, SortBySize, ToggleHidden, ToggleModifiedColumn, ToggleSelected,
    ToggleSizeColumn, Trash,
};
use crate::actions::workspace::{
    AttachTo, OpenLinkedFiles, OpenLinkedTerminal, SendMovesTo, SplitPane,
};
use crate::layout;
use crate::settings::{Settings, Theme};

use super::chrome::docked_title_suffix;
use super::filter::SearchField;
use super::link::{Link, Member};
use super::panel::WindowPanel;
use super::workspace::Workspace;

/// The file pane's colors, from the theme.
fn files_style(theme: &Theme) -> FilesStyle {
    FilesStyle {
        directory: theme.files_directory,
        executable: theme.files_executable,
        selection: theme.files_selection,
        border: theme.files_border,
        text: theme.files_text,
        text_muted: theme.files_text_muted,
        error: theme.files_error,
    }
}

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
    /// In a hidden group, and so not drawn.
    pub(super) hidden: bool,
    /// The watch on the directory in view, once started; see
    /// [`Self::start_watching`].
    watching: Option<Watching>,
    /// The search bar's field, once the bar has been opened; see
    /// `super::filter`.
    pub(super) search: Option<SearchField>,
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
    /// The watch on the directory in view: `None` where it cannot be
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

impl Focusable for FilesPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FilesPanel {
    pub fn new(cwd: PathBuf, cx: &mut Context<Self>) -> Self {
        Self {
            pane: cx.new(|cx| {
                // How a new pane shows its rows, as the settings say.
                let mut pane = FilesPane::new(cwd);
                pane.set_view_options(Settings::get(cx).files.view);
                pane
            }),
            focus: cx.focus_handle(),
            link: None,
            workspace: WeakEntity::new_invalid(),
            hidden: false,
            watching: None,
            search: None,
        }
    }

    /// The directory now in view.
    pub(super) fn cwd(&self, cx: &App) -> PathBuf {
        self.pane.read(cx).cwd.clone()
    }

    /// Read the directory now in view, off the UI thread — a listing touches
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

    /// Watch the directory in view, and each one the pane moves to after,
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

    /// Point the watch, if there is one, at the directory now in view.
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
        self.pane
            .update(cx, |files, _| files.set_cwd(dir.to_path_buf()));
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

    /// Open what is at `path`: go into a directory, or open a file as the
    /// workspace does (see [`Workspace::open_file`]): with the opener
    /// (`[files] opener`, the desktop's application for it by default), or
    /// in a terminal pane for an application that runs in one. Why a file
    /// could not be opened shows as a notice.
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
        let me = cx.entity_id();
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.open_file(path, me, window, cx);
        });
    }

    // The file pane's actions. Which keys reach them is the keymap's
    // business; see `crate::keymap`.

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.move_cursor(-1));
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.move_cursor(1));
        cx.notify();
    }

    fn extend_selection_up(
        &mut self,
        _: &ExtendSelectionUp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane.update(cx, |files, _| files.extend_cursor(-1));
        cx.notify();
    }

    fn extend_selection_down(
        &mut self,
        _: &ExtendSelectionDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane.update(cx, |files, _| files.extend_cursor(1));
        cx.notify();
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.select_all());
        cx.notify();
    }

    fn clear_selection(&mut self, _: &ClearSelection, window: &mut Window, cx: &mut Context<Self>) {
        if self.searching() {
            return self.close_search(window, cx);
        }
        self.pane.update(cx, |files, _| files.select_cursor_only());
        cx.notify();
    }

    /// Go into the directory under the cursor, as `l` does with vim's keys:
    /// a file is left alone, to be opened by Open.
    fn enter_directory(&mut self, _: &EnterDirectory, _: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .pane
            .read(cx)
            .cursor_entry()
            .filter(|entry| entry.kind.is_dir())
            .map(|entry| entry.path.clone())
        else {
            return;
        };
        self.navigate_to(path, cx);
        cx.notify();
    }

    fn go_to_top(&mut self, _: &GoToTop, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.cursor_to_end(false));
        cx.notify();
    }

    fn go_to_bottom(&mut self, _: &GoToBottom, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.cursor_to_end(true));
        cx.notify();
    }

    /// Move the cursor `pages` pages of rows (half ones allowed), as many
    /// rows as the list shows at once.
    fn jump_pages(&mut self, pages: f32, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| {
            let rows = (files.page_rows() as f32 * pages).round() as isize;
            files.jump_cursor(if rows == 0 {
                pages.signum() as isize
            } else {
                rows
            });
        });
        cx.notify();
    }

    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(-1.0, cx);
    }

    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(1.0, cx);
    }

    fn half_page_up(&mut self, _: &HalfPageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(-0.5, cx);
    }

    fn half_page_down(&mut self, _: &HalfPageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(0.5, cx);
    }

    fn toggle_selected(&mut self, _: &ToggleSelected, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.toggle_and_step());
        cx.notify();
    }

    fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        self.open_selected(window, cx);
        cx.notify();
    }

    /// Ctrl+H: show the names starting with `.`, or leave them out.
    fn toggle_hidden(&mut self, _: &ToggleHidden, _: &mut Window, cx: &mut Context<Self>) {
        self.pane
            .update(cx, |pane, _| pane.set_show_hidden(!pane.show_hidden()));
        cx.notify();
    }

    /// Sort by `key`, from the smallest up; by the key already sorted by, the
    /// other way round.
    fn sort_by(&mut self, key: SortKey, cx: &mut Context<Self>) {
        self.pane.update(cx, |pane, _| {
            let now = pane.sort();
            let reverse = now.key == key && !now.reverse;
            pane.set_sort(Sort { key, reverse });
        });
        cx.notify();
    }

    fn sort_by_name(&mut self, _: &SortByName, _: &mut Window, cx: &mut Context<Self>) {
        self.sort_by(SortKey::Name, cx);
    }

    fn sort_by_size(&mut self, _: &SortBySize, _: &mut Window, cx: &mut Context<Self>) {
        self.sort_by(SortKey::Size, cx);
    }

    fn sort_by_modified(&mut self, _: &SortByModified, _: &mut Window, cx: &mut Context<Self>) {
        self.sort_by(SortKey::Modified, cx);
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

    /// Show `columns` beside the name in this pane.
    fn set_columns(&mut self, columns: Columns, cx: &mut Context<Self>) {
        self.pane.update(cx, |pane, _| pane.set_columns(columns));
        cx.notify();
    }

    fn toggle_size_column(&mut self, _: &ToggleSizeColumn, _: &mut Window, cx: &mut Context<Self>) {
        let mut columns = self.view_options(cx).columns;
        columns.size = !columns.size;
        self.set_columns(columns, cx);
    }

    fn toggle_modified_column(
        &mut self,
        _: &ToggleModifiedColumn,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut columns = self.view_options(cx).columns;
        columns.modified = !columns.modified;
        self.set_columns(columns, cx);
    }

    /// The paths of the entries an operation takes: the selection, or the
    /// row under the cursor.
    fn target_paths(&self, cx: &App) -> Vec<PathBuf> {
        self.pane
            .read(cx)
            .targets()
            .into_iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.copy_files(paths, false, cx));
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.copy_files(paths, true, cx));
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let into = self.cwd(cx);
        let _ = self.workspace.update(cx, |w, cx| w.paste_files(into, cx));
    }

    fn trash(&mut self, _: &Trash, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self.workspace.update(cx, |w, cx| w.trash_files(paths, cx));
    }

    fn delete_for_good(&mut self, _: &DeleteForGood, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.ask_delete_for_good(paths, window, cx));
    }

    fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .pane
            .read(cx)
            .cursor_entry()
            .map(|entry| entry.path.clone())
        else {
            return;
        };
        let me = cx.entity_id();
        let _ = self
            .workspace
            .update(cx, |w, cx| w.ask_rename(me, path, window, cx));
    }

    fn create(&mut self, _: &Create, window: &mut Window, cx: &mut Context<Self>) {
        let (me, dir) = (cx.entity_id(), self.cwd(cx));
        let _ = self
            .workspace
            .update(cx, |w, cx| w.ask_create(me, dir, window, cx));
    }

    /// Offer the applications the entry under the cursor can be opened with.
    fn open_with(&mut self, _: &OpenWith, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        let Some(path) = self
            .pane
            .read(cx)
            .cursor_entry()
            .map(|entry| entry.path.clone())
        else {
            return;
        };
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.ask_open_with(path, me, window, cx);
        });
    }

    /// Backspace. From the search field it reaches here only when the field
    /// is empty (the field passes the key on then), and means nothing: the
    /// bar stays as it is.
    fn go_to_parent(&mut self, _: &GoToParent, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_focused(window, cx) {
            return;
        }
        if let Some(parent) = self.pane.read(cx).cwd.parent() {
            self.navigate_to(parent.to_path_buf(), cx);
        }
        cx.notify();
    }

    fn go_home(&mut self, _: &GoHome, window: &mut Window, cx: &mut Context<Self>) {
        // In the search field, Home is the field's.
        if self.search_focused(window, cx) {
            return;
        }
        if let Some(home) = home_dir() {
            self.navigate_to(home, cx);
        }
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
        Some(docked_title_suffix(
            cx.entity_id(),
            &Settings::get(cx).theme,
        ))
    }
}

impl Render for FilesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity_id();
        let theme = Settings::get(cx).theme.clone();
        let search_bar = self.search_bar(&theme, window, cx);
        let mut keys = gpui::KeyContext::default();
        keys.add(context::FILES);
        // vim's keys are characters, which the search field takes while it
        // has the keyboard.
        if Settings::get(cx).files.vim_keys && !self.search_focused(window, cx) {
            keys.add(context::VIM);
        }
        let workspace = self.workspace.clone();
        let focus = self.focus.clone();
        let pane = self.pane.clone();
        div()
            .id(("files-pane", cx.entity_id()))
            .key_context(keys)
            .track_focus(&self.focus)
            // What draws text without a color of its own (the search field)
            // takes the listing's.
            .text_color(gpui::rgb(theme.files_text))
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::extend_selection_up))
            .on_action(cx.listener(Self::extend_selection_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::clear_selection))
            .on_action(cx.listener(Self::search))
            .on_action(cx.listener(Self::close_search_action))
            .on_action(cx.listener(Self::focus_list))
            .on_key_down(cx.listener(Self::type_to_search))
            .on_action(cx.listener(Self::enter_directory))
            .on_action(cx.listener(Self::go_to_top))
            .on_action(cx.listener(Self::go_to_bottom))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::half_page_up))
            .on_action(cx.listener(Self::half_page_down))
            .on_action(cx.listener(Self::toggle_selected))
            .on_action(cx.listener(Self::open))
            .on_action(cx.listener(Self::open_with))
            .on_action(cx.listener(Self::toggle_hidden))
            .on_action(cx.listener(Self::sort_by_name))
            .on_action(cx.listener(Self::sort_by_size))
            .on_action(cx.listener(Self::sort_by_modified))
            .on_action(cx.listener(Self::toggle_size_column))
            .on_action(cx.listener(Self::toggle_modified_column))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::trash))
            .on_action(cx.listener(Self::delete_for_good))
            .on_action(cx.listener(Self::rename))
            .on_action(cx.listener(Self::create))
            .on_action(cx.listener(Self::go_to_parent))
            .on_action(cx.listener(Self::go_home))
            .child(
                FilesPaneElement::new(self.pane.clone(), files_style(&theme))
                    .when_some(search_bar, |element, bar| element.filter_field(bar))
                    .on_open({
                        let panel = cx.entity().downgrade();
                        move |entry, window, cx| {
                            let (path, kind) = (entry.path.clone(), entry.kind);
                            let _ = panel
                                .update(cx, |panel, cx| panel.open_path(path, kind, window, cx));
                        }
                    })
                    .on_drop({
                        let workspace = self.workspace.clone();
                        move |drop, window, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                workspace.drop_files(drop, window, cx);
                            });
                        }
                    }),
            )
            .context_menu(move |menu, window, cx| {
                // Asked when the menu opens: whether a split is allowed
                // depends on what sends to this pane, which the workspace
                // keeps.
                let can_split = workspace
                    .upgrade()
                    .is_some_and(|workspace| workspace.read(cx).can_split(this));
                let columns = pane.read(cx).columns();
                let sort = pane.read(cx).sort();
                let sort_focus = focus.clone();
                menu.action_context(focus.clone())
                    .menu("Open With…", Box::new(OpenWith))
                    .separator()
                    .menu("Copy", Box::new(Copy))
                    .menu("Cut", Box::new(Cut))
                    .menu("Paste", Box::new(Paste))
                    .menu("Rename…", Box::new(Rename))
                    .menu("New File or Folder…", Box::new(Create))
                    .menu("Move to Trash", Box::new(Trash))
                    .menu("Delete for Good…", Box::new(DeleteForGood))
                    .separator()
                    // The key sorted by is checked, with the way it goes;
                    // choosing it again turns the order round.
                    .submenu("Sort By", window, cx, move |menu, _window, _cx| {
                        let item = |menu: PopupMenu, key, title: &str, action| {
                            let on = sort.key == key;
                            let label = match (on, sort.reverse) {
                                (false, _) => title.to_string(),
                                (true, false) => format!("{title} ↑"),
                                (true, true) => format!("{title} ↓"),
                            };
                            // The whole binding as the hint: `, n`, not `,`.
                            crate::shortcut::menu_item_with_check(
                                menu,
                                label,
                                on,
                                action,
                                sort_focus.clone(),
                            )
                        };
                        let menu = menu.action_context(sort_focus.clone());
                        let menu = item(menu, SortKey::Name, "Name", Box::new(SortByName));
                        let menu = item(menu, SortKey::Size, "Size", Box::new(SortBySize));
                        item(
                            menu,
                            SortKey::Modified,
                            "Modified",
                            Box::new(SortByModified),
                        )
                    })
                    .menu_with_check("Show Size", columns.size, Box::new(ToggleSizeColumn))
                    .menu_with_check(
                        "Show Modified",
                        columns.modified,
                        Box::new(ToggleModifiedColumn),
                    )
                    .separator()
                    .menu("Open Linked Terminal", Box::new(OpenLinkedTerminal(this)))
                    .menu("Open Linked File Pane", Box::new(OpenLinkedFiles(this)))
                    .menu_with_disabled("Split", Box::new(SplitPane(this)), !can_split)
                    .separator()
                    .menu("Send Moves To…", Box::new(SendMovesTo(this)))
                    .menu("Attach To…", Box::new(AttachTo(this)))
            })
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
            dir: self.cwd(cx),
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
