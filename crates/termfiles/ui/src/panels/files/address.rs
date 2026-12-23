//! A file pane's address bar: the directory shown as a row of crumbs, one
//! for each directory on the way to it, and a field its path is typed in.
//!
//! A click on a crumb goes to its directory. One on the `>` after it opens
//! the folders in that directory (see [`folders`]), to go into another of
//! them. Where there is no room for every crumb, the first ones are gathered
//! behind a `…`, which lists them.
//! The path is the one the UI shows: through the archive, for a mount.
//!
//! The field is put in place of the crumbs by a double click on the bar
//! beside them, Edit Path in the bar's own right-click menu, or Ctrl+L
//! (`files::EditPath`), with the whole path selected. Enter
//! (`files::GoToPath`) goes there: into a folder or an archive, or onto a
//! file in its folder. A path with nothing at it is said so, the field
//! kept to correct it. Escape (`files::CancelEditPath`), or focus going
//! elsewhere in the window, puts the crumbs back.
//!
//! [`folders`]: super::folders

use std::cell::Cell;
use std::rc::Rc;

use gpui::{AnyElement, ClickEvent, ClipboardItem, MouseButton, Pixels, SharedString, px, rgb};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::list::{List, ListState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Icon, IconName, Sizable as _};
use termfiles_files_protocol::expand_user_path;
use termfiles_files_ui::home_dir;

use crate::actions::files::{CancelEditPath, EditPath, GoToPath};

use super::folders::{Folders, Place};
use super::*;

/// The room beside a crumb's name, within it.
const CRUMB_PADDING: f32 = 5.0;

/// The room the `>` between two crumbs takes.
const BETWEEN: f32 = 18.0;

/// How big that `>` is drawn.
const CHEVRON: f32 = 12.0;

/// How tall the crumbs, and what is between them, are.
const CRUMB_HEIGHT: f32 = 22.0;

/// The room kept beside the crumbs, for the double click that edits.
const BESIDE: f32 = 24.0;

/// What the address bar keeps from one frame to the next.
#[derive(Default)]
pub struct Address {
    /// The path being typed, while one is.
    editing: Option<Editing>,
    /// The list open under the bar, while one is.
    list: Option<OpenList>,
    /// How wide the crumbs' room was last drawn, which says how many of
    /// them there is room for.
    width: Rc<Cell<Pixels>>,
    /// Whether the right button was last pressed on the bar: the menu about
    /// to open is then the bar's own. The pane has one menu for the whole of
    /// it, as two, one in the other, would both open.
    pub pressed: Rc<Cell<bool>>,
}

/// A path being typed.
struct Editing {
    input: Entity<InputState>,
    _events: Subscription,
}

/// A list open under the bar.
struct OpenList {
    under: Under,
    list: Entity<ListState<Folders>>,
}

/// What a list is opened under.
#[derive(Clone, PartialEq)]
enum Under {
    /// The `>` after this directory.
    After(PathBuf),
    /// The `…` this many of the first crumbs are behind.
    Rest(usize),
}

/// A directory on the way to the one shown.
#[derive(Clone, Debug, PartialEq)]
struct Crumb {
    name: SharedString,
    path: PathBuf,
}

/// The crumbs of `path`, from the root down.
fn crumbs(path: &Path) -> Vec<Crumb> {
    let mut crumbs: Vec<_> = path
        .ancestors()
        .map(|path| Crumb {
            name: path
                .file_name()
                .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
                .into_owned()
                .into(),
            path: path.to_path_buf(),
        })
        .collect();
    crumbs.reverse();
    crumbs
}

/// How many of the first crumbs, each as wide as `widths` says, are left
/// out for the others to fit in `room`, `rest` being what the `…` then
/// takes. The last is always kept.
fn left_out(widths: &[f32], rest: f32, room: f32) -> usize {
    if widths.iter().sum::<f32>() <= room {
        return 0;
    }
    let mut taken = rest;
    let kept = widths
        .iter()
        .rev()
        .take_while(|width| {
            taken += **width;
            taken <= room
        })
        .count();
    widths.len() - kept.max(1)
}

impl FilesPanel {
    /// What is drawn in the pane's header: the crumbs, or the field while a
    /// path is typed.
    pub fn address_bar(
        &self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(editing) = &self.address.editing else {
            return self.crumbs_bar(theme, window, cx);
        };
        let size = window.text_style().font_size.to_pixels(window.rem_size());
        div()
            .key_context(context::FILES_PATH)
            .debug_selector(|| "path-field".to_string())
            .flex_1()
            .min_w_0()
            // The path typed where the crumbs were.
            .pl(px(CRUMB_PADDING))
            .text_color(rgb(theme.files_text))
            .child(
                Input::new(&editing.input)
                    .appearance(false)
                    .small()
                    .px_0()
                    .text_size(size),
            )
            .into_any_element()
    }

    fn crumbs_bar(&self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let shown = self.shown_path(cx);
        let mut crumbs = crumbs(&shown);
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let wide = |name: &SharedString| {
            let run = style.to_run(name.len());
            let line = window
                .text_system()
                .shape_line(name.clone(), size, &[run], None);
            f32::from(line.width) + 1.0 + 2.0 * CRUMB_PADDING
        };
        let widths: Vec<f32> = crumbs
            .iter()
            .enumerate()
            .map(|(ix, crumb)| wide(&crumb.name) + if ix == 0 { 0.0 } else { BETWEEN })
            .collect();
        let width = self.address.width.get();
        // Before it has been drawn, all of them: the next frame knows.
        let out = if width > px(0.0) {
            let rest = size + px(2.0 * CRUMB_PADDING);
            left_out(&widths, f32::from(rest), f32::from(width) - BESIDE)
        } else {
            0
        };
        let kept = crumbs.split_off(out);
        // The `>` after `dir`, where `ix` crumbs are before it.
        let between = |ix: usize, dir: &Path, cx: &mut Context<Self>| {
            let selector = format!("after {}", dir.display());
            let trigger = Button::new(("after", ix))
                .ghost()
                .small()
                .debug_selector(move || selector.clone())
                .accessibility_label(format!("Folders in {}", dir.display()))
                .h(px(CRUMB_HEIGHT))
                .w(px(BETWEEN))
                .px_0()
                .rounded(px(6.0))
                .text_color(rgb(theme.files_text_muted))
                .child(Icon::new(IconName::ChevronRight).size(px(CHEVRON)));
            let under = Under::After(dir.to_path_buf());
            self.popover(("folders", ix).into(), under, trigger, cx)
        };

        let mut bar = div()
            .id("address-bar")
            .debug_selector(|| "address-bar".to_string())
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Right, {
                let pressed = self.address.pressed.clone();
                move |_, _, _| pressed.set(true)
            })
            // A crumb keeps its presses, so these are beside them.
            .on_click(cx.listener(|panel, event: &ClickEvent, window, cx| {
                if event.click_count() == 2 {
                    panel.edit_path(&EditPath, window, cx);
                }
            }))
            .child(self.measure(cx));
        if !crumbs.is_empty() {
            let trigger = Button::new("rest")
                .ghost()
                .small()
                .debug_selector(|| "crumb-rest".to_string())
                .accessibility_label("Parent folders")
                .h(px(CRUMB_HEIGHT))
                .w(size + px(2.0 * CRUMB_PADDING))
                .px_0()
                .rounded(px(6.0))
                .text_color(rgb(theme.files_text_muted))
                .child("…");
            bar = bar.child(self.popover("rest-list".into(), Under::Rest(out), trigger, cx));
        }
        let last = kept.len() - 1;
        for (ix, crumb) in kept.into_iter().enumerate() {
            if let Some(before) = crumb.path.parent() {
                bar = bar.child(between(out + ix, before, cx));
            }
            let color = if ix == last {
                theme.files_text
            } else {
                theme.files_text_muted
            };
            let selector = format!("crumb {}", crumb.path.display());
            let button = Button::new(("crumb", out + ix))
                .ghost()
                .small()
                .debug_selector(move || selector.clone())
                .accessibility_label(crumb.name.clone())
                .h(px(CRUMB_HEIGHT))
                .max_w_full()
                .px(px(CRUMB_PADDING))
                .rounded(px(6.0))
                .text_color(rgb(color))
                .child(
                    div()
                        .min_w_0()
                        .text_size(size)
                        .truncate()
                        .child(crumb.name.clone()),
                )
                .on_click(cx.listener(move |panel, _, window, cx| {
                    // Not the bar's too, whose double click edits.
                    cx.stop_propagation();
                    panel.go_to_chosen(crumb.path.clone(), window, cx);
                }));
            // Where a name alone is too long for the bar, it is cut.
            bar = bar.child(div().min_w_0().child(button));
        }
        bar.into_any_element()
    }

    /// Notes how wide the bar is drawn, and has it drawn again when that
    /// has changed.
    fn measure(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let width = self.address.width.clone();
        let panel = cx.entity().downgrade();
        gpui::canvas(
            move |bounds, window, cx| {
                if width.replace(bounds.size.width) != bounds.size.width {
                    window.defer(cx, move |_, cx| {
                        let _ = panel.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// `trigger` with the list it opens `under` it.
    fn popover(
        &self,
        id: gpui::ElementId,
        under: Under,
        trigger: Button,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = self.address.list.as_ref().filter(|it| it.under == under);
        let list = open.map(|open| open.list.clone());
        let height = list
            .as_ref()
            .map(|list| list.read(cx).delegate().height())
            .unwrap_or_default();
        let panel = cx.entity().downgrade();
        Popover::new(id)
            .trigger(trigger)
            .trigger_style(gpui::StyleRefinement::default().min_w_0())
            .open(list.is_some())
            .on_open_change(move |open, window, cx| {
                let _ = panel.update(cx, |panel, cx| {
                    if *open {
                        panel.open_list(under.clone(), window, cx);
                    } else if panel.lists_under(&under) {
                        panel.close_list(cx);
                    }
                });
            })
            .p_0()
            .w(px(260.0))
            .h(height)
            .content(move |_, _, _| {
                div().size_full().children(list.as_ref().map(|list| {
                    List::new(list)
                        .small()
                        .p_1()
                        .search_placeholder("Search folders")
                }))
            })
    }

    fn lists_under(&self, under: &Under) -> bool {
        self.address
            .list
            .as_ref()
            .is_some_and(|open| open.under == *under)
    }

    /// Open the list of what is `under`: the folders of a directory, read off the UI thread, or the directories left out.
    fn open_list(&mut self, under: Under, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown_path(cx);
        let panel = cx.entity().downgrade();
        let delegate = match &under {
            Under::After(dir) => Folders::reading(dir, &shown, panel),
            Under::Rest(out) => {
                let places = crumbs(&shown).into_iter().take(*out);
                Folders::of(places.map(Place::from).collect(), panel)
            }
        };
        let list = cx.new(|cx| ListState::new(delegate, window, cx).searchable(true));
        list.update(cx, |list, cx| list.focus(window, cx));
        if let Under::After(dir) = &under {
            let hidden = self.view_options(cx).show_hidden;
            Folders::read(&list, dir.clone(), hidden, window, cx);
        }
        self.address.list = Some(OpenList { under, list });
        cx.notify();
    }

    /// Close the list open under the bar, if one is.
    pub fn close_list(&mut self, cx: &mut Context<Self>) {
        if self.address.list.take().is_some() {
            cx.notify();
        }
    }

    /// Go to `dir`, chosen in the bar or in a list of it. The directory
    /// shown is left as it is, its cursor and selection too.
    pub fn go_to_chosen(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.close_list(cx);
        self.focus.focus(window, cx);
        if dir != self.shown_path(cx) {
            self.go_to(dir, window, cx);
        }
    }

    /// The path of the directory shown, as the bar shows it.
    fn shown_path(&self, cx: &App) -> PathBuf {
        let state = self.pane.read(cx).state();
        state.shown_path.as_ref().unwrap_or(&state.cwd).clone()
    }

    pub fn edit_path(&mut self, _: &EditPath, window: &mut Window, cx: &mut Context<Self>) {
        self.close_list(cx);
        let path = self.shown_path(cx).to_string_lossy().into_owned();
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |input, cx| {
            input.set_value(path.clone(), window, cx);
            input.set_selected_range(0..path.len(), cx);
            input.focus(window, cx);
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |panel, _input, event: &InputEvent, window, cx| {
                // Not by the window losing focus: the path may be in another,
                // to be copied from there.
                if matches!(event, InputEvent::Blur) && window.is_window_active() {
                    panel.stop_editing_path(window, cx);
                }
            },
        );
        self.address.editing = Some(Editing {
            input,
            _events: events,
        });
        cx.notify();
    }

    pub fn cancel_edit_path(
        &mut self,
        _: &CancelEditPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_editing_path(window, cx);
    }

    /// Put the crumbs back, and give the listing focus if the field had it.
    pub fn stop_editing_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.path_focused(window, cx);
        if self.address.editing.take().is_none() {
            return;
        }
        if focused {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Go to the path typed: a relative one from the directory shown.
    pub fn go_to_path(&mut self, _: &GoToPath, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.address.editing else {
            return;
        };
        let typed = editing.input.read(cx).value().trim().to_string();
        let shown = self.shown_path(cx);
        if typed.is_empty() || Path::new(&typed) == shown {
            return self.stop_editing_path(window, cx);
        }
        let path = plain(&shown.join(expand_user_path(&typed, home_dir().as_deref())));
        // Into an archive, or a folder in one.
        let into = path.is_dir()
            || crate::work::Core::get(cx)
                .ask(|answer| {
                    termfiles_protocol::work::Command::ThroughArchive(path.clone(), answer)
                })
                .is_some();
        if !into && !path.exists() {
            let why = format!("there is no file or folder at {}", path.display());
            let _ = self.workspace.update(cx, |workspace, cx| {
                let _ = workspace.show_notice(Err(why), cx);
            });
            return;
        }
        self.stop_editing_path(window, cx);
        if into {
            self.go_to(path, window, cx);
        } else {
            self.show_path(&path, false, window, cx);
        }
    }

    /// Whether a path is being typed, with the field in focus.
    pub fn path_focused(&self, window: &Window, cx: &App) -> bool {
        self.address.editing.as_ref().is_some_and(|editing| {
            let focus = editing.input.read(cx).focus_handle(cx);
            focus.contains_focused(window, cx)
        })
    }

    /// Whether what is typed goes to the bar, its field or an open list's,
    /// so that the listing's keys are out.
    pub fn address_focused(&self, window: &Window, cx: &App) -> bool {
        self.path_focused(window, cx) || self.address.list.is_some()
    }
}

/// `path` with its `.` and `..` worked out by name alone, as a shell's `cd`
/// does: `..` in a folder reached by a link is the folder the link is in.
fn plain(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    plain
}

/// The address bar's own right-click menu.
pub fn menu(menu: PopupMenu, focus: &FocusHandle, pane: &Entity<FilesPane>) -> PopupMenu {
    let pane = pane.clone();
    menu.action_context(focus.clone())
        .menu("Edit Path", Box::new(EditPath))
        .item(PopupMenuItem::new("Copy Path").on_click(move |_, _, cx| {
            let path = pane.read(cx).state().display_path();
            cx.write_to_clipboard(ClipboardItem::new_string(path));
        }))
}

impl From<Crumb> for Place {
    fn from(crumb: Crumb) -> Self {
        Self {
            name: crumb.name,
            path: crumb.path,
        }
    }
}

#[cfg(feature = "testing")]
impl FilesPanel {
    /// The path being typed, if one is.
    pub fn path_typed(&self, cx: &App) -> Option<String> {
        let editing = self.address.editing.as_ref()?;
        Some(editing.input.read(cx).value().to_string())
    }

    /// The names in the list open under the bar, if one is.
    pub fn listed_places(&self, cx: &App) -> Option<Vec<String>> {
        let open = self.address.list.as_ref()?;
        Some(open.list.read(cx).delegate().names())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_a_crumb_for_each_directory_on_the_way() {
        let names = |path: &str| -> Vec<String> {
            crumbs(Path::new(path))
                .into_iter()
                .map(|crumb| format!("{} {}", crumb.name, crumb.path.display()))
                .collect()
        };
        assert_eq!(names("/a/b"), ["/ /", "a /a", "b /a/b"]);
        assert_eq!(names("/"), ["/ /"]);
    }

    #[test]
    fn the_first_crumbs_give_way() {
        let widths = [10.0, 30.0, 30.0, 30.0];
        assert_eq!(left_out(&widths, 20.0, 100.0), 0, "room for all");
        assert_eq!(left_out(&widths, 20.0, 99.0), 2, "the … takes some too");
        assert_eq!(left_out(&widths, 20.0, 50.0), 3);
        assert_eq!(left_out(&widths, 20.0, 5.0), 3, "the last is kept");
    }

    #[test]
    fn dots_in_a_path_typed_are_worked_out() {
        assert_eq!(plain(Path::new("/a/b/../c/./d")), Path::new("/a/c/d"));
        assert_eq!(plain(Path::new("/../a")), Path::new("/a"));
    }
}
