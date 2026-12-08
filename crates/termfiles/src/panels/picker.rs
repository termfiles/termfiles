//! The window as `termfiles pick` opens it (see [`crate::picking`]): a bar
//! above the dock says what is being chosen, with Cancel and Choose (or a
//! name and Save), and the file panes choose from where they are.
//!
//! - A file, or files: Enter (or a double click) on a file chooses it,
//!   with `--multiple` the selection's files with it; Choose does the same
//!   for the file pane last used. An archive is chosen as a file, not gone
//!   into (Open as Folder still goes in).
//! - A folder: Choose takes the folder the pane is in; with `--multiple`,
//!   the folders selected, if any are.
//! - A place to save: the name is typed in the bar (Enter on a file puts
//!   its name there), and Save takes it in the pane's folder; a name taken
//!   asks to be saved again, to replace it.
//!
//! With `--multiple`, Add (Shift+Enter) keeps what the pane has and
//! choosing goes on, in another folder say; what is chosen at the end comes
//! with everything added.
//!
//! Nothing inside an archive can be chosen: its mount goes when termfiles
//! closes. Ctrl+Enter is Choose. Closing the window is Cancel.

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{Action, Context, Entity, EntityId, IntoElement, Subscription, Window, div, px, rgb};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};

use crate::actions::picker::{Add as PickerAdd, Choose as PickerChoose};
use crate::archives::Archives;
use crate::picking::{PickRequest, write_choice};
use crate::settings::Settings;
use crate::shortcut;

use super::chrome::field_frame;
use super::files::FilesPanel;
use super::panel::Panel;
use super::workspace::Workspace;

/// What is being chosen, while termfiles is a file chooser.
pub(super) struct Picker {
    request: PickRequest,
    /// The name to save as, for `--save`.
    pub(super) name: Option<Entity<InputState>>,
    /// The taken name a Save has been asked again for, to replace it.
    replace: Option<PathBuf>,
    /// What was added with `--multiple`, to be chosen with the rest.
    pub(super) added: Vec<PathBuf>,
    _name_enter: Option<Subscription>,
}

impl Picker {
    /// Choosing files, not folders or a place to save: Enter on a file
    /// chooses it, and an archive is a file.
    pub(super) fn picks_files(&self) -> bool {
        !self.request.directory && !self.request.save
    }
}

impl Workspace {
    /// Be the file chooser `request` asks for.
    pub fn start_picking(
        &mut self,
        request: PickRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (name, enter) = if request.save {
            let offered = request.offered_name();
            let name = cx.new(|cx| InputState::new(window, cx).default_value(offered));
            let enter = cx.subscribe_in(&name, window, |workspace, _, event, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    workspace.choose(None, window, cx);
                }
            });
            name.update(cx, |name, cx| name.focus(window, cx));
            (Some(name), Some(enter))
        } else {
            (None, None)
        };
        self.picker = Some(Picker {
            request,
            name,
            replace: None,
            added: Vec::new(),
            _name_enter: enter,
        });
        cx.notify();
    }

    /// Whether this window is choosing files, as Enter on one chooses it.
    pub(super) fn picks_files(&self) -> bool {
        self.picker.as_ref().is_some_and(Picker::picks_files)
    }

    /// The file pane to choose from: `from`, or the one with the keyboard,
    /// or the one that had it last, or the first.
    fn picking_pane(
        &self,
        from: Option<EntityId>,
        window: &Window,
        cx: &gpui::App,
    ) -> Option<Entity<FilesPanel>> {
        let files = |panel: Panel| match panel {
            Panel::Files(files) => Some(files),
            _ => None,
        };
        let panes: Vec<Entity<FilesPanel>> =
            self.all_panels(cx).into_iter().filter_map(files).collect();
        let by_id = |id: EntityId| panes.iter().find(|pane| pane.entity_id() == id).cloned();
        from.and_then(by_id)
            .or_else(|| self.focused_panel(window, cx).and_then(files))
            .or_else(|| {
                self.sends
                    .most_recent(|id| panes.iter().any(|pane| pane.entity_id() == id))
                    .and_then(by_id)
            })
            .or_else(|| panes.first().cloned())
    }

    /// `files::Open` on a file, while choosing: choose it (with the
    /// selection, for `--multiple`), or for a save take its name.
    pub(super) fn picked_file(
        &mut self,
        path: PathBuf,
        from: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &self.picker else {
            return;
        };
        if let Some(name) = picker.name.clone() {
            let file = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            name.update(cx, |name, cx| {
                name.set_value(file, window, cx);
                name.focus(window, cx);
            });
            return;
        }
        if picker.request.directory {
            let _ = self.show_notice(Err("choose a folder: go into it, and Choose".into()), cx);
            return;
        }
        if picker.request.multiple {
            // The selection is the pane's, which is being updated while it
            // hands this over: it is read once that is done.
            cx.defer_in(window, move |workspace, window, cx| {
                let chosen = workspace.chosen_files(Some(from), window, cx);
                let chosen = workspace.with_added(chosen);
                workspace.finish(chosen, cx);
            });
            return;
        }
        self.finish(Ok(vec![path]), cx);
    }

    /// Choose (`picker::Choose`, the bar's Choose or Save): what the file
    /// pane `from` (or the last used) has, as the request says.
    pub(super) fn choose(
        &mut self,
        from: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &self.picker else {
            return;
        };
        let request = picker.request.clone();
        let chosen = if request.save {
            match self.save_place(from, window, cx) {
                Some(chosen) => chosen,
                None => return,
            }
        } else {
            let now = self.chosen_now(from, window, cx);
            self.with_added(now)
        };
        self.finish(chosen, cx);
    }

    /// What the pane has to choose, files or folders as the request asks.
    fn chosen_now(
        &self,
        from: Option<EntityId>,
        window: &Window,
        cx: &gpui::App,
    ) -> Result<Vec<PathBuf>, String> {
        if self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.request.directory)
        {
            self.chosen_folders(from, window, cx)
        } else {
            self.chosen_files(from, window, cx)
        }
    }

    /// `now` after what was added, each path once; what was added alone
    /// when the pane has nothing to choose.
    fn with_added(&self, now: Result<Vec<PathBuf>, String>) -> Result<Vec<PathBuf>, String> {
        let added = self
            .picker
            .as_ref()
            .map(|picker| picker.added.clone())
            .unwrap_or_default();
        match now {
            Ok(now) => Ok(joined(added, now)),
            Err(_) if !added.is_empty() => Ok(added),
            Err(why) => Err(why),
        }
    }

    /// Add (`picker::Add`, the bar's Add): with `--multiple`, keep what the
    /// pane `from` (or the last used) has, to go on choosing elsewhere.
    pub(super) fn add_to_chosen(
        &mut self,
        from: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &self.picker else {
            return;
        };
        if !picker.request.multiple || picker.request.save {
            let _ = self.show_notice(Err("only one can be chosen: Choose it".into()), cx);
            return;
        }
        match self.chosen_now(from, window, cx) {
            Ok(now) => {
                if let Some(picker) = &mut self.picker {
                    picker.added = joined(std::mem::take(&mut picker.added), now);
                }
                cx.notify();
            }
            Err(why) => {
                let _ = self.show_notice(Err(why), cx);
            }
        }
    }

    /// What was added, for the chosen pane: `None` outside a pick of many.
    pub(super) fn added_to_choose(&self) -> Option<Vec<PathBuf>> {
        let picker = self.picker.as_ref()?;
        (picker.request.multiple && !picker.request.save).then(|| picker.added.clone())
    }

    /// Take `path` back from what was added (the chosen pane's Remove).
    pub(super) fn remove_added(&mut self, path: &Path, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.picker {
            picker.added.retain(|added| added != path);
        }
        cx.notify();
    }

    /// Show `path`, one added, in the file pane last used: its folder, the
    /// cursor on it.
    pub(super) fn show_added(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(pane), Some(dir), Some(name)) = (
            self.picking_pane(None, window, cx),
            path.parent(),
            path.file_name(),
        ) else {
            return;
        };
        let (dir, name) = (dir.to_path_buf(), name.to_string_lossy().into_owned());
        pane.update(cx, |files, cx| {
            files.go_to(dir, window, cx);
            files.pane.update(cx, |pane, _| pane.put_cursor_on(&name));
            cx.notify();
        });
        Panel::Files(pane).focus(cx).focus(window, cx);
    }

    /// Clear (`picker::ClearAdded`, the bar's Clear): take back all added.
    pub(super) fn clear_added(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.picker {
            picker.added.clear();
        }
        cx.notify();
    }

    /// The files the pane has under the cursor, or selected: one, or with
    /// `--multiple` every one selected.
    fn chosen_files(
        &self,
        from: Option<EntityId>,
        window: &Window,
        cx: &gpui::App,
    ) -> Result<Vec<PathBuf>, String> {
        let pane = self
            .picking_pane(from, window, cx)
            .ok_or("there is no file pane to choose from")?;
        let multiple = self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.request.multiple);
        let listing = pane.read(cx).pane.read(cx);
        let mut files: Vec<PathBuf> = listing
            .targets()
            .into_iter()
            .map(|entry| entry.path.clone())
            .filter(|path| !path.is_dir())
            .collect();
        if !multiple {
            let cursor = listing.cursor_entry().map(|entry| entry.path.clone());
            files = cursor.filter(|path| !path.is_dir()).into_iter().collect();
        }
        if files.is_empty() {
            return Err("choose a file: put the cursor on one, or select some".into());
        }
        Ok(files)
    }

    /// The folder the pane is in, or with `--multiple` the folders
    /// selected, if any are.
    fn chosen_folders(
        &self,
        from: Option<EntityId>,
        window: &Window,
        cx: &gpui::App,
    ) -> Result<Vec<PathBuf>, String> {
        let pane = self
            .picking_pane(from, window, cx)
            .ok_or("there is no file pane to choose from")?;
        let multiple = self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.request.multiple);
        let panel = pane.read(cx);
        if multiple {
            let selected: Vec<PathBuf> = panel
                .pane
                .read(cx)
                .selected_entries()
                .into_iter()
                .map(|entry| entry.path.clone())
                .filter(|path| path.is_dir())
                .collect();
            if !selected.is_empty() {
                return Ok(selected);
            }
        }
        Ok(vec![panel.cwd(cx)])
    }

    /// The place to save to: the name typed, in the pane's folder. A name
    /// taken is asked to be saved again first; `None` while it is.
    fn save_place(
        &mut self,
        from: Option<EntityId>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Result<Vec<PathBuf>, String>> {
        let Some(pane) = self.picking_pane(from, window, cx) else {
            return Some(Err("there is no file pane to save from".into()));
        };
        let dir = pane.read(cx).cwd(cx);
        let picker = self.picker.as_mut()?;
        let name = picker
            .name
            .as_ref()
            .map(|name| name.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if !termfiles_files::is_name(&name) {
            return Some(Err(if name.is_empty() {
                "type a name to save as".into()
            } else {
                format!("“{name}” is not a name")
            }));
        }
        let path = dir.join(&name);
        if path.is_dir() {
            return Some(Err(format!("{name} is a folder")));
        }
        if path.symlink_metadata().is_ok() && picker.replace.as_ref() != Some(&path) {
            picker.replace = Some(path);
            let _ = self.show_notice(
                Ok(format!("{name} is there already: Save again to replace it")),
                cx,
            );
            return None;
        }
        Some(Ok(vec![path]))
    }

    /// Write out what was chosen and close, or say why it cannot be.
    fn finish(&mut self, chosen: Result<Vec<PathBuf>, String>, cx: &mut Context<Self>) {
        let Some(picker) = &self.picker else {
            return;
        };
        let in_archive = chosen.as_ref().ok().and_then(|paths| {
            let archives = Archives::get(cx)?;
            paths
                .iter()
                .find(|path| archives.mount_holding(path).is_some())
        });
        if in_archive.is_some() {
            let why = "a file inside an archive cannot be chosen: the archive is closed once termfiles is";
            let _ = self.show_notice(Err(why.into()), cx);
            return;
        }
        let written = chosen.and_then(|paths| {
            write_choice(picker.request.output.as_deref(), &paths)
                .map_err(|err| format!("cannot write what was chosen: {err}"))
        });
        match written {
            Ok(()) => cx.quit(),
            Err(why) => {
                let _ = self.show_notice(Err(why), cx);
            }
        }
    }

    /// Cancel (`picker::Cancel`, the bar's Cancel): close, choosing nothing.
    pub(super) fn cancel_picking(&mut self, cx: &mut Context<Self>) {
        cx.quit();
    }

    /// The bar saying what is being chosen, while choosing.
    pub(super) fn render_picker(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let picker = self.picker.as_ref()?;
        let theme = &Settings::get(cx).theme;
        let (border, background, text, muted) = (
            theme.pane_border,
            theme.title_background,
            theme.title_text,
            theme.files_text_muted,
        );
        let save = picker.request.save;
        let multiple = picker.request.multiple && !save;
        let added = picker.added.len();
        let added_names = picker
            .added
            .iter()
            .map(|path| {
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
            })
            .collect::<Vec<_>>()
            .join(", ");
        let middle = match &picker.name {
            // Framed as a file pane's search field is, with the keyboard. The
            // field pads its text itself, so the frame does not.
            Some(name) => field_frame(theme, true)
                .flex_1()
                .min_w_0()
                .child(Input::new(name).appearance(false).small())
                .into_any_element(),
            None => div()
                .flex_1()
                .text_xs()
                .text_color(rgb(muted))
                .child(picking_hint(&picker.request, multiple, window))
                .into_any_element(),
        };
        Some(
            div()
                .id("picker")
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .w_full()
                .px(px(8.0))
                .py(px(4.0))
                .border_b_1()
                .border_color(rgb(border))
                .bg(rgb(background))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(text))
                        .child(picker.request.prompt()),
                )
                .child(middle)
                .when(multiple && added > 0, |bar| {
                    bar.child(
                        div()
                            .max_w(px(320.0))
                            .truncate()
                            .text_xs()
                            .text_color(rgb(text))
                            .child(format!("{added} added: {added_names}")),
                    )
                    .child(
                        Button::new("picker-clear")
                            .label("Clear")
                            .on_click(cx.listener(|workspace, _, _, cx| workspace.clear_added(cx))),
                    )
                })
                .when(multiple, |bar| {
                    bar.child(Button::new("picker-add").label("Add").on_click(cx.listener(
                        |workspace, _, window, cx| workspace.add_to_chosen(None, window, cx),
                    )))
                })
                .child(
                    Button::new("picker-cancel")
                        .label("Cancel")
                        .on_click(cx.listener(|workspace, _, _, cx| workspace.cancel_picking(cx))),
                )
                .child(
                    Button::new("picker-choose")
                        .label(if save { "Save" } else { "Choose" })
                        .primary()
                        .on_click(cx.listener(|workspace, _, window, cx| {
                            workspace.choose(None, window, cx)
                        })),
                ),
        )
    }
}

/// `added`, then those of `now` not in it.
fn joined(mut added: Vec<PathBuf>, now: Vec<PathBuf>) -> Vec<PathBuf> {
    for path in now {
        if !added.contains(&path) {
            added.push(path);
        }
    }
    added
}

/// What to do, for the bar to say while nothing is being named: the keys
/// as the keymap binds them now, or the buttons' names once nothing is.
pub(super) fn picking_hint(request: &PickRequest, multiple: bool, window: &Window) -> String {
    let keys = |action: &dyn Action, name: &str| {
        shortcut::text_for_action(action, window).unwrap_or_else(|| name.to_string())
    };
    if request.directory {
        let choose = shortcut::named_with_keys("Choose", &PickerChoose, window);
        format!("Go into the folder, and {choose}")
    } else if multiple {
        let add = keys(&PickerAdd, "Add");
        format!("Enter on a file chooses it; {add} adds the selection, to go on in another folder")
    } else {
        let choose = keys(&PickerChoose, "Choose");
        format!("Enter on a file chooses it; {choose} chooses what is selected")
    }
}
