//! Drawing a file pane: the listing with its search bar, the actions its
//! keys reach, drops onto it, and its right-click menu.

use super::*;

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
            .on_action(cx.listener(Self::open_as_folder))
            .on_action(cx.listener(Self::compress))
            .on_action(cx.listener(Self::extract))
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
                    // A column's name sorts by it, as Files: Sort by does.
                    .on_sort({
                        let panel = cx.entity().downgrade();
                        move |key, _window, cx| {
                            let _ = panel.update(cx, |panel, cx| panel.sort_by(key, cx));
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
                let group_lock = super::super::immutable::group_lock(&workspace, this, cx);
                let view = pane.read(cx).view_options();
                let (columns, sort) = (view.columns, view.sort);
                let sort_focus = focus.clone();
                // Offered for a file that could be an archive, whatever its
                // extension says (a `.jar` is a zip): read as the menu opens.
                let archive_here = pane
                    .read(cx)
                    .cursor_entry()
                    .filter(|entry| !entry.kind.is_dir())
                    .is_some_and(|entry| crate::archives::holds_archive(&entry.path));
                let menu = menu
                    .action_context(focus.clone())
                    .menu("Open With…", Box::new(OpenWith));
                let menu = if archive_here {
                    menu.menu("Open as Folder", Box::new(OpenAsFolder))
                        .menu("Extract Here", Box::new(Extract))
                } else {
                    menu
                };
                menu.separator()
                    .menu("Copy", Box::new(Copy))
                    .menu("Cut", Box::new(Cut))
                    .menu("Paste", Box::new(Paste))
                    .menu("Rename…", Box::new(Rename))
                    .menu("New File or Folder…", Box::new(Create))
                    .menu("Compress…", Box::new(Compress))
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
                    .menu(
                        "Open Linked Terminal",
                        Box::new(OpenLinkedTerminal(this.into())),
                    )
                    .menu(
                        "Open Linked File Pane",
                        Box::new(OpenLinkedFiles(this.into())),
                    )
                    .menu_with_disabled("Split", Box::new(SplitPane(this.into())), !can_split)
                    .separator()
                    .menu("Send Moves To…", Box::new(SendMovesTo(this.into())))
                    .menu("Attach To…", Box::new(AttachTo(this.into())))
                    .when_some(group_lock, |menu, (node, immutable)| {
                        menu.separator().menu(
                            super::super::immutable::lock_label(immutable),
                            Box::new(ToggleImmutableGroup(node.into())),
                        )
                    })
            })
    }
}
