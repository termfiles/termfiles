//! What a file pane's keys and menu do: moving the cursor and the
//! selection, opening, how the rows are shown, and working on files.
//! Which keys reach them is the keymap's business; see `crate::keymap`.

use super::*;

impl FilesPanel {
    pub(super) fn select_previous(
        &mut self,
        _: &SelectPrevious,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane.update(cx, |files, _| files.move_cursor(-1));
        cx.notify();
    }

    pub(super) fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.move_cursor(1));
        cx.notify();
    }

    pub(super) fn extend_selection_up(
        &mut self,
        _: &ExtendSelectionUp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane.update(cx, |files, _| files.extend_cursor(-1));
        cx.notify();
    }

    pub(super) fn extend_selection_down(
        &mut self,
        _: &ExtendSelectionDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane.update(cx, |files, _| files.extend_cursor(1));
        cx.notify();
    }

    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.select_all());
        cx.notify();
    }

    pub(super) fn clear_selection(
        &mut self,
        _: &ClearSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.searching() {
            return self.close_search(window, cx);
        }
        self.pane.update(cx, |files, _| files.select_cursor_only());
        cx.notify();
    }

    /// Go into the directory or archive under the cursor, as `l` does with
    /// vim's keys: another file is left alone, to be opened by Open.
    pub(super) fn enter_directory(
        &mut self,
        _: &EnterDirectory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, kind)) = self
            .pane
            .read(cx)
            .cursor_entry()
            .map(|entry| (entry.path.clone(), entry.kind))
        else {
            return;
        };
        if kind.is_dir() {
            self.navigate_to(path, cx);
        } else if crate::archives::is_archive(&path) {
            // An archive is a folder to go into.
            self.enter_archive(path, PathBuf::new(), window, cx);
        }
        cx.notify();
    }

    pub(super) fn go_to_top(&mut self, _: &GoToTop, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.cursor_to_end(false));
        cx.notify();
    }

    pub(super) fn go_to_bottom(&mut self, _: &GoToBottom, _: &mut Window, cx: &mut Context<Self>) {
        self.pane.update(cx, |files, _| files.cursor_to_end(true));
        cx.notify();
    }

    /// Move the cursor `pages` pages of rows (half ones allowed), as many
    /// rows as the list shows at once.
    pub(super) fn jump_pages(&mut self, pages: f32, cx: &mut Context<Self>) {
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

    pub(super) fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(-1.0, cx);
    }

    pub(super) fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(1.0, cx);
    }

    pub(super) fn half_page_up(&mut self, _: &HalfPageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_pages(-0.5, cx);
    }

    pub(super) fn half_page_down(
        &mut self,
        _: &HalfPageDown,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jump_pages(0.5, cx);
    }

    pub(super) fn toggle_selected(
        &mut self,
        _: &ToggleSelected,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pane.update(cx, |files, _| files.toggle_and_step());
        cx.notify();
    }

    pub(super) fn open(&mut self, _: &Open, window: &mut Window, cx: &mut Context<Self>) {
        self.open_selected(window, cx);
        cx.notify();
    }

    /// Make `change` to how this pane shows its rows.
    pub(super) fn change_view(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut ViewOptions),
    ) {
        let mut view = self.view_options(cx);
        change(&mut view);
        self.set_view_options(view, cx);
    }

    /// Ctrl+H: show the names starting with `.`, or leave them out.
    pub(super) fn toggle_hidden(
        &mut self,
        _: &ToggleHidden,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_view(cx, |view| view.show_hidden = !view.show_hidden);
    }

    /// Sort by `key`, from the smallest up; by the key already sorted by, the
    /// other way round.
    pub(super) fn sort_by(&mut self, key: SortKey, cx: &mut Context<Self>) {
        self.change_view(cx, |view| {
            let reverse = view.sort.key == key && !view.sort.reverse;
            view.sort = Sort { key, reverse };
        });
    }

    pub(super) fn sort_by_name(&mut self, _: &SortByName, _: &mut Window, cx: &mut Context<Self>) {
        self.sort_by(SortKey::Name, cx);
    }

    pub(super) fn sort_by_size(&mut self, _: &SortBySize, _: &mut Window, cx: &mut Context<Self>) {
        self.sort_by(SortKey::Size, cx);
    }

    pub(super) fn sort_by_modified(
        &mut self,
        _: &SortByModified,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sort_by(SortKey::Modified, cx);
    }

    pub(super) fn toggle_size_column(
        &mut self,
        _: &ToggleSizeColumn,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_view(cx, |view| view.columns.size = !view.columns.size);
    }

    pub(super) fn toggle_modified_column(
        &mut self,
        _: &ToggleModifiedColumn,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change_view(cx, |view| view.columns.modified = !view.columns.modified);
    }

    /// The paths of the entries an operation takes: the selection, or the
    /// row under the cursor.
    pub(super) fn target_paths(&self, cx: &App) -> Vec<PathBuf> {
        self.pane
            .read(cx)
            .targets()
            .into_iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    pub(super) fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.copy_files(paths, false, cx));
    }

    pub(super) fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.copy_files(paths, true, cx));
    }

    pub(super) fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let into = self.cwd(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.paste_files(into, window, cx));
    }

    pub(super) fn trash(&mut self, _: &Trash, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.trash_files(paths, window, cx));
    }

    pub(super) fn delete_for_good(
        &mut self,
        _: &DeleteForGood,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |w, cx| w.ask_delete_for_good(paths, window, cx));
    }

    pub(super) fn rename(&mut self, _: &Rename, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn create(&mut self, _: &Create, window: &mut Window, cx: &mut Context<Self>) {
        let (me, dir) = (cx.entity_id(), self.cwd(cx));
        let _ = self
            .workspace
            .update(cx, |w, cx| w.ask_create(me, dir, window, cx));
    }

    /// Offer the applications the entry under the cursor can be opened with.
    pub(super) fn open_with(&mut self, _: &OpenWith, window: &mut Window, cx: &mut Context<Self>) {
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

    /// Go into the file under the cursor as an archive, whatever its name
    /// says it is. One that is not an archive says so when it fails to
    /// mount; a directory is gone into as ever.
    pub(super) fn open_as_folder(
        &mut self,
        _: &OpenAsFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, kind)) = self
            .pane
            .read(cx)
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
    pub(super) fn compress(&mut self, _: &Compress, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        let paths = self.target_paths(cx);
        let _ = self.workspace.update(cx, |workspace, cx| {
            workspace.ask_compress(me, paths, window, cx);
        });
    }

    /// Take the selected archives, or the one under the cursor, apart beside
    /// them (see `panels::extract`).
    pub(super) fn extract(&mut self, _: &Extract, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        let paths = self.target_paths(cx);
        let _ = self
            .workspace
            .update(cx, |workspace, cx| workspace.extract(me, paths, window, cx));
    }

    /// Backspace. From the search field it reaches here only when the field
    /// is empty (the field passes the key on then), and means nothing: the
    /// bar stays as it is.
    pub(super) fn go_to_parent(
        &mut self,
        _: &GoToParent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.search_focused(window, cx) {
            return;
        }
        // Up from the top of an archive is out of it, onto it.
        if !self.leave_archive(cx)
            && let Some(parent) = self.pane.read(cx).cwd.parent()
        {
            self.navigate_to(parent.to_path_buf(), cx);
        }
        cx.notify();
    }

    pub(super) fn go_home(&mut self, _: &GoHome, window: &mut Window, cx: &mut Context<Self>) {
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
