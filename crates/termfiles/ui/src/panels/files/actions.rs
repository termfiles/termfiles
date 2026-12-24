//! What a file pane's keys and menu do: moving the cursor and the
//! selection, opening, how the rows are shown, and working on files.
//! Which keys reach them is the keymap's business; see `crate::keymap`.

use super::*;

impl FilesPanel {
    /// `by` lines down in the listing: rows, or in a grid lines of tiles.
    fn lines(&self, by: isize, cx: &App) -> Step {
        Step {
            lines: by,
            across: self.pane.read(cx).across(),
        }
    }

    pub fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::MoveCursor(self.lines(-1, cx)), cx);
    }

    pub fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::MoveCursor(self.lines(1, cx)), cx);
    }

    pub fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::MoveCursor(Step::entries(-1)), cx);
    }

    pub fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::MoveCursor(Step::entries(1)), cx);
    }

    pub fn extend_selection_up(
        &mut self,
        _: &ExtendSelectionUp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send(Command::ExtendCursor(self.lines(-1, cx)), cx);
    }

    pub fn extend_selection_down(
        &mut self,
        _: &ExtendSelectionDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send(Command::ExtendCursor(self.lines(1, cx)), cx);
    }

    pub fn extend_selection_left(
        &mut self,
        _: &ExtendSelectionLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send(Command::ExtendCursor(Step::entries(-1)), cx);
    }

    pub fn extend_selection_right(
        &mut self,
        _: &ExtendSelectionRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.send(Command::ExtendCursor(Step::entries(1)), cx);
    }

    pub fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::SelectAll, cx);
    }

    pub fn clear_selection(
        &mut self,
        _: &ClearSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.searching() {
            return self.close_search(window, cx);
        }
        self.send(Command::ClearCursor, cx);
    }

    /// Go into the directory or archive under the cursor, as `l` does with
    /// vim's keys: another file is left alone, to be opened by Open.
    pub fn enter_directory(
        &mut self,
        _: &EnterDirectory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, kind)) = self
            .pane
            .read(cx)
            .state()
            .cursor_entry()
            .map(|entry| (entry.path.clone(), entry.kind))
        else {
            return;
        };
        if kind.is_dir() {
            self.navigate_to(path, cx);
        } else if crate::work::Core::get(cx)
            .ask(|answer| termfiles_protocol::work::Command::IsArchive(path.clone(), answer))
        {
            // An archive is a folder to go into.
            self.enter_archive(path, PathBuf::new(), window, cx);
        }
        cx.notify();
    }

    pub fn go_to_top(&mut self, _: &GoToTop, _: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::CursorToEnd(false), cx);
    }

    pub fn go_to_bottom(&mut self, _: &GoToBottom, _: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::CursorToEnd(true), cx);
    }

    /// Move the cursor `pages` pages (half ones allowed), each as many lines
    /// as the listing shows at once.
    pub fn jump_pages(&mut self, pages: f32, cx: &mut Context<Self>) {
        let lines = (self.pane.read(cx).page_lines() as f32 * pages).round() as isize;
        let lines = if lines == 0 {
            pages.signum() as isize
        } else {
            lines
        };
        self.send(Command::JumpCursor(self.lines(lines, cx)), cx);
    }

    pub fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(-1.0, cx);
    }

    pub fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(1.0, cx);
    }

    pub fn half_page_up(&mut self, _: &HalfPageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(-0.5, cx);
    }

    pub fn half_page_down(&mut self, _: &HalfPageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(0.5, cx);
    }

    pub fn toggle_selected(&mut self, _: &ToggleSelected, _: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::ToggleAndStep, cx);
    }

    pub fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        self.open_selected(window, cx);
        cx.notify();
    }

    /// Make `change` to how this pane shows its rows.
    pub fn change_view(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ViewOptions)) {
        let mut view = self.view_options(cx);
        change(&mut view);
        self.set_view_options(view, cx);
    }

    /// Ctrl+H: show the names starting with `.`, or leave them out.
    pub fn toggle_hidden(&mut self, _: &ToggleHidden, _: &mut Window, cx: &mut Context<Self>) {
        self.change_view(cx, |view| view.show_hidden = !view.show_hidden);
    }

    /// Ctrl+G: show a grid of tiles, or the list again.
    pub fn toggle_grid(&mut self, _: &ToggleGrid, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_arrangement(Arrangement::Grid, cx);
    }

    /// Ctrl+Shift+G: show columns, or the list again.
    pub fn toggle_columns(&mut self, _: &ToggleColumns, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_arrangement(Arrangement::Columns, cx);
    }

    /// Show `arrangement`, or the list again where it is shown already.
    fn toggle_arrangement(&mut self, arrangement: Arrangement, cx: &mut Context<Self>) {
        self.change_view(cx, |view| {
            view.arrangement = if view.arrangement == arrangement {
                Arrangement::List
            } else {
                arrangement
            };
        });
    }

    /// Preview the file under the cursor in the last column, or do not.
    pub fn toggle_preview_column(
        &mut self,
        _: &TogglePreviewColumn,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_view(cx, |view| view.preview = !view.preview);
    }

    /// Sort by `key`, from the smallest up; by the key already sorted by, the
    /// other way round.
    pub fn sort_by(&mut self, key: SortKey, cx: &mut Context<Self>) {
        self.change_view(cx, |view| {
            let reverse = view.sort.key == key && !view.sort.reverse;
            view.sort = Sort { key, reverse };
        });
    }

    pub fn sort_by_name(&mut self, _: &SortByName, _: &mut Window, cx: &mut Context<Self>) {
        self.sort_by(SortKey::Name, cx);
    }

    pub fn sort_by_size(&mut self, _: &SortBySize, _: &mut Window, cx: &mut Context<Self>) {
        self.sort_by(SortKey::Size, cx);
    }

    pub fn sort_by_modified(&mut self, _: &SortByModified, _: &mut Window, cx: &mut Context<Self>) {
        self.sort_by(SortKey::Modified, cx);
    }

    pub fn toggle_size_column(
        &mut self,
        _: &ToggleSizeColumn,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_view(cx, |view| view.columns.size = !view.columns.size);
    }

    pub fn toggle_modified_column(
        &mut self,
        _: &ToggleModifiedColumn,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_view(cx, |view| view.columns.modified = !view.columns.modified);
    }

    /// The paths of the entries an operation takes: the selection, or the
    /// row under the cursor.
    pub fn target_paths(&self, cx: &App) -> Vec<PathBuf> {
        self.pane
            .read(cx)
            .state()
            .targets()
            .into_iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    pub fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.copy_files(paths, false, cx));
    }

    pub fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.copy_files(paths, true, cx));
    }

    pub fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let into = self.cwd(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.paste_files(into, window, cx));
    }

    pub fn trash(&mut self, _: &Trash, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.trash_files(paths, window, cx));
    }

    pub fn delete_permanently(
        &mut self,
        _: &DeletePermanently,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.ask_delete_permanently(paths, window, cx));
    }

    pub fn create(&mut self, _: &Create, window: &mut Window, cx: &mut Context<Self>) {
        let (me, dir) = (cx.entity_id(), self.cwd(cx));
        let _ = self
            .workspace
            .update(cx, |w, cx| w.ask_create(me, dir, window, cx));
    }

    /// Offer the applications the entry under the cursor can be opened with.
    pub fn open_with(&mut self, _: &OpenWith, _window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        let Some(path) = self
            .pane
            .read(cx)
            .state()
            .cursor_entry()
            .map(|entry| entry.path.clone())
        else {
            return;
        };
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.ask_open_with(path, me, cx);
        });
    }

    /// Open a preview pane beside this one, showing the entry under the
    /// cursor (see [`Workspace::open_in_preview`](super::super::workspace::Workspace::open_in_preview)).
    pub fn open_in_preview(
        &mut self,
        _: &OpenInPreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let me = cx.entity_id();
        let Some(path) = self
            .pane
            .read(cx)
            .state()
            .cursor_entry()
            .map(|entry| entry.path.clone())
        else {
            return;
        };
        // Opening beside this pane reads it, and it is being updated here.
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.open_in_preview(path, me, window, cx);
            });
        });
    }

    /// Go into the file under the cursor as an archive, whatever its name
    /// says it is. One that is not an archive reports an error when it fails to
    /// mount; a directory is entered as usual.
    pub fn open_as_folder(
        &mut self,
        _: &OpenAsFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, kind)) = self
            .pane
            .read(cx)
            .state()
            .cursor_entry()
            .map(|entry| (entry.path.clone(), entry.kind))
        else {
            return;
        };
        if kind.is_dir() {
            self.navigate_to(path, cx);
        } else {
            self.enter_archive(path, PathBuf::new(), window, cx);
        }
        cx.notify();
    }

    /// Make an archive of the selected entries, or the one under the cursor:
    /// the workspace asks its format and name (see `panels::compress`).
    pub fn compress(&mut self, _: &Compress, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        let paths = self.target_paths(cx);
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.ask_compress(me, paths, window, cx);
        });
    }

    /// Extract the selected archives, or the one under the cursor, beside
    /// them (see `panels::extract`).
    pub fn extract(&mut self, _: &Extract, _window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |workspace, cx| workspace.extract(me, paths, cx));
    }

    /// Backspace. From the search field it reaches here only when the field
    /// is empty (the field passes the key on then), and means nothing: the
    /// bar stays as it is.
    pub fn go_to_parent(&mut self, _: &GoToParent, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_focused(window, cx) {
            return;
        }
        // Up from the top of an archive is out of it, onto it.
        if !self.leave_archive(cx)
            && let Some(parent) = self.pane.read(cx).state().cwd.parent()
        {
            self.navigate_to(parent.to_path_buf(), cx);
        }
        cx.notify();
    }

    pub fn go_home(&mut self, _: &GoHome, window: &mut Window, cx: &mut Context<Self>) {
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
