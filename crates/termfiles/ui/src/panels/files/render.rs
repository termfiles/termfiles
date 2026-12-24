//! Drawing a file pane: the listing with its search bar, the actions its
//! keys reach, drops onto it, and its right-click menu.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{Div, EntityId, Stateful};

use super::*;
use crate::panels::drops::TakesDrops as _;

/// The file pane's colors, from the theme.
pub fn files_style(theme: &Theme) -> FilesStyle {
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
        let theme = crate::settings::get(cx).theme.clone();
        let search_bar = self.search_bar(&theme, window, cx);
        let mut keys = gpui::KeyContext::default();
        // While a name is typed in a row, or in the address bar, the listing's keys are out: a key
        // the field leaves would act on the listing otherwise, as Backspace
        // at the start of the name does (the field passes it on, there being
        // nothing to delete), which would go to the parent folder.
        let typing = self.rename_focused(window, cx) || self.address_focused(window, cx);
        if !typing {
            keys.add(context::FILES);
        }
        // vim's keys are characters, which the search field takes while it
        // has focus.
        if crate::settings::get(cx).files.vim_keys && !self.search_focused(window, cx) && !typing {
            keys.add(context::VIM);
        }
        // Left and right are the text's own in a field.
        let arrangement = self.view_options(cx).arrangement;
        if !self.search_focused(window, cx) && !typing {
            match arrangement {
                Arrangement::List => {}
                Arrangement::Grid => keys.add(context::GRID),
                Arrangement::Columns => keys.add(context::COLUMNS),
            }
        }
        let menu = Menu {
            panel: cx.entity_id(),
            pane: self.pane.clone(),
            focus: self.focus.clone(),
            workspace: self.workspace.clone(),
            on_address: self.address.pressed.clone(),
        };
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
            .files_actions(arrangement, cx)
            .child(self.listing(search_bar, &theme, window, cx))
            .context_menu(move |popup, window, cx| menu.build(popup, window, cx))
    }
}

impl FilesPanel {
    /// The listing, with the search bar over it while there is one: opening
    /// what is chosen, sorting by a column's name, and taking drops.
    fn listing(
        &self,
        search_bar: Option<impl IntoElement + 'static>,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FilesPaneElement {
        let address = self.address_bar(theme, window, cx);
        let typing_path = self.path_focused(window, cx);
        FilesPaneElement::new(self.pane.clone(), files_style(theme))
            .address(address, typing_path)
            .when_some(search_bar, |element, bar| element.filter_field(bar))
            .when_some(
                self.name_field(theme, window, cx),
                |element, (path, field)| element.name_field(path, field),
            )
            .on_open({
                let panel = cx.entity().downgrade();
                move |entry, window, cx| {
                    let (path, kind) = (entry.path.clone(), entry.kind);
                    let _ = panel.update(cx, |panel, cx| panel.open_path(path, kind, window, cx));
                }
            })
            // A column's name sorts by it, as Files: Sort by does.
            .on_sort({
                let panel = cx.entity().downgrade();
                move |key, _window, cx| {
                    let _ = panel.update(cx, |panel, cx| panel.sort_by(key, cx));
                }
            })
            .when_some(self.preview_column(theme, cx), |element, preview| {
                element.preview(preview)
            })
            .on_go({
                let panel = cx.entity().downgrade();
                move |dir, entry, _window, cx| {
                    let name = entry.map(|entry| entry.name.as_str());
                    let _ = panel.update(cx, |panel, cx| panel.go_to_column(dir, name, cx));
                }
            })
            .on_drop(FilesPanel::TAKES, {
                let panel = cx.entity().downgrade();
                move |dropped, window, cx| {
                    let _ = panel.update(cx, |panel, cx| panel.take_drop(dropped, window, cx));
                }
            })
    }
}

/// The file pane's actions, each run on it: those that mean something to a
/// grid or to a list alone only in that `arrangement`, and the change to a grid
/// only where one is allowed, so the palette offers them there.
trait FilesActions {
    fn files_actions(self, arrangement: Arrangement, cx: &mut Context<FilesPanel>) -> Self;
}

impl FilesActions for Stateful<Div> {
    fn files_actions(self, arrangement: Arrangement, cx: &mut Context<FilesPanel>) -> Self {
        self.on_action(cx.listener(FilesPanel::select_previous))
            .on_action(cx.listener(FilesPanel::select_next))
            .on_action(cx.listener(FilesPanel::extend_selection_up))
            .on_action(cx.listener(FilesPanel::extend_selection_down))
            .on_action(cx.listener(FilesPanel::select_all))
            .on_action(cx.listener(FilesPanel::clear_selection))
            .on_action(cx.listener(FilesPanel::search))
            .on_action(cx.listener(FilesPanel::close_search_action))
            .on_action(cx.listener(FilesPanel::focus_list))
            .on_key_down(cx.listener(FilesPanel::type_to_search))
            .on_action(cx.listener(FilesPanel::enter_directory))
            .on_action(cx.listener(FilesPanel::go_to_top))
            .on_action(cx.listener(FilesPanel::go_to_bottom))
            .on_action(cx.listener(FilesPanel::page_up))
            .on_action(cx.listener(FilesPanel::page_down))
            .on_action(cx.listener(FilesPanel::half_page_up))
            .on_action(cx.listener(FilesPanel::half_page_down))
            .on_action(cx.listener(FilesPanel::toggle_selected))
            .on_action(cx.listener(FilesPanel::open))
            .on_action(cx.listener(FilesPanel::open_with))
            .on_action(cx.listener(FilesPanel::open_in_preview))
            .on_action(cx.listener(FilesPanel::open_as_folder))
            .on_action(cx.listener(FilesPanel::compress))
            .on_action(cx.listener(FilesPanel::extract))
            .on_action(cx.listener(FilesPanel::toggle_hidden))
            .on_action(cx.listener(FilesPanel::sort_by_name))
            .on_action(cx.listener(FilesPanel::sort_by_size))
            .on_action(cx.listener(FilesPanel::sort_by_modified))
            .on_action(cx.listener(FilesPanel::copy))
            .on_action(cx.listener(FilesPanel::cut))
            .on_action(cx.listener(FilesPanel::paste))
            .on_action(cx.listener(FilesPanel::trash))
            .on_action(cx.listener(FilesPanel::delete_permanently))
            .on_action(cx.listener(FilesPanel::rename))
            .on_action(cx.listener(FilesPanel::confirm_rename))
            .on_action(cx.listener(FilesPanel::cancel_rename))
            .on_action(cx.listener(FilesPanel::edit_path))
            .on_action(cx.listener(FilesPanel::go_to_path))
            .on_action(cx.listener(FilesPanel::cancel_edit_path))
            .on_action(cx.listener(FilesPanel::create))
            .on_action(cx.listener(FilesPanel::go_to_parent))
            .on_action(cx.listener(FilesPanel::go_home))
            .on_action(cx.listener(FilesPanel::toggle_columns))
            .map(|pane| match arrangement {
                Arrangement::List => pane
                    .on_action(cx.listener(FilesPanel::toggle_size_column))
                    .on_action(cx.listener(FilesPanel::toggle_modified_column)),
                Arrangement::Grid => pane
                    .on_action(cx.listener(FilesPanel::select_left))
                    .on_action(cx.listener(FilesPanel::select_right))
                    .on_action(cx.listener(FilesPanel::extend_selection_left))
                    .on_action(cx.listener(FilesPanel::extend_selection_right)),
                Arrangement::Columns => {
                    pane.on_action(cx.listener(FilesPanel::toggle_preview_column))
                }
            })
            .when(crate::settings::get(cx).files.allows_grid(), |pane| {
                pane.on_action(cx.listener(FilesPanel::toggle_grid))
            })
    }
}

/// What the file pane's right-click menu needs of it.
struct Menu {
    panel: EntityId,
    pane: Entity<FilesPane>,
    focus: FocusHandle,
    workspace: WeakEntity<Workspace>,
    /// Whether it was opened on the address bar, which has its own.
    on_address: Rc<Cell<bool>>,
}

impl Menu {
    /// The menu: opening the file at the cursor, working on the files, how
    /// the listing is sorted and laid out, which columns it shows, and what
    /// every pane's menu ends with.
    fn build(
        &self,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let (pane, focus) = (&self.pane, &self.focus);
        if self.on_address.take() {
            return super::address::menu(menu, focus, pane);
        }
        let view = pane.read(cx).state().view_options();
        let (columns, sort) = (view.columns, view.sort);
        let arrangement = view.arrangement;
        let sort_focus = focus.clone();
        // Offered for a file that could be an archive, whatever its
        // extension says (a `.jar` is a zip): read as the menu opens.
        let archive_here = pane
            .read(cx)
            .state()
            .cursor_entry()
            .filter(|entry| !entry.kind.is_dir())
            .is_some_and(|entry| {
                crate::work::Core::get(cx).ask(|answer| {
                    termfiles_protocol::work::Command::HoldsArchive(entry.path.clone(), answer)
                })
            });
        let on_file = pane
            .read(cx)
            .state()
            .cursor_entry()
            .is_some_and(|entry| !entry.kind.is_dir());
        let menu = menu
            .action_context(focus.clone())
            .menu("Open With…", Box::new(OpenWith));
        let menu = if on_file {
            menu.menu("Open in Preview", Box::new(OpenInPreview))
        } else {
            menu
        };
        let menu = if archive_here {
            menu.menu("Open as Folder", Box::new(OpenAsFolder))
                .menu("Extract Here", Box::new(Extract))
        } else {
            menu
        };
        let menu = menu
            .separator()
            .menu("Copy", Box::new(Copy))
            .menu("Cut", Box::new(Cut))
            .menu("Paste", Box::new(Paste))
            .menu("Rename", Box::new(Rename))
            .menu("New File or Folder…", Box::new(Create))
            .menu("Compress…", Box::new(Compress))
            .menu("Move to Trash", Box::new(Trash))
            .menu("Delete Permanently…", Box::new(DeletePermanently))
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
            });
        let menu = if crate::settings::get(cx).files.allows_grid() {
            let on = arrangement == Arrangement::Grid;
            menu.menu_with_check("Show as Grid", on, Box::new(ToggleGrid))
        } else {
            menu
        };
        let menu = menu.menu_with_check(
            "Show as Columns",
            arrangement == Arrangement::Columns,
            Box::new(ToggleColumns),
        );
        // Only a list has a size and a time beside the names, and only columns a
        // preview after them.
        let menu = match arrangement {
            Arrangement::List => menu
                .menu_with_check("Show Size", columns.size, Box::new(ToggleSizeColumn))
                .menu_with_check(
                    "Show Modified",
                    columns.modified,
                    Box::new(ToggleModifiedColumn),
                ),
            Arrangement::Grid => menu,
            Arrangement::Columns => {
                menu.menu_with_check("Show Preview", view.preview, Box::new(TogglePreviewColumn))
            }
        };
        pane_items(
            menu,
            self.panel,
            PaneKind::Files,
            &self.workspace,
            window,
            cx,
        )
    }
}
