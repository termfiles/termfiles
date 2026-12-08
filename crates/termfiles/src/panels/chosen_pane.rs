//! A pane listing what has been added to be chosen, while termfiles is a
//! file chooser of many (`termfiles pick --multiple`; see
//! [`super::picker`]): each with Remove, and Clear for them all. A click on
//! one shows it in the file pane last used.
//!
//! `pick --multiple` opens one beside the file pane. It is in no directory
//! and follows none, like the file log; a layout places one with
//! `chosen = {}`, and Picker: Open Chosen Pane (`picker::OpenChosen`) opens
//! one. Outside a pick of many it says there is nothing to choose.

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render, SharedString,
    Subscription, WeakEntity, Window, div, px, rgb,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};

use crate::actions::picker::Add as PickerAdd;
use crate::layout;
use crate::settings::Settings;
use crate::shortcut;

use super::chrome::docked_title_suffix;
use super::panel::{WindowPanel, home_relative};
use super::workspace::Workspace;

pub struct ChosenPanel {
    pub(super) focus: FocusHandle,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// Whose picker it lists, and for its title bar to tell whether its
    /// group is immutable.
    pub(super) workspace: WeakEntity<Workspace>,
    /// Redraws it when the workspace changes, as what was added does.
    pub(super) _workspace: Option<Subscription>,
}

impl ChosenPanel {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            hidden: false,
            workspace: WeakEntity::new_invalid(),
            _workspace: None,
        }
    }

    /// What was added, or `None` outside a pick of many.
    pub(super) fn added(&self, cx: &App) -> Option<Vec<PathBuf>> {
        let workspace = self.workspace.upgrade()?;
        workspace.read(cx).added_to_choose()
    }

    /// Run `f` on the workspace, if it is still there, once this pane is
    /// done being updated: what `f` does may read it.
    fn on_workspace(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
        window: &mut Window,
    ) {
        let workspace = self.workspace.clone();
        window.defer(cx, move |window, cx| {
            if let Some(workspace) = workspace.upgrade() {
                workspace.update(cx, |workspace, cx| f(workspace, window, cx));
            }
        });
    }
}

impl EventEmitter<PanelEvent> for ChosenPanel {}

impl Focusable for ChosenPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for ChosenPanel {
    fn panel_name(&self) -> &'static str {
        "chosen"
    }

    /// A pane in a hidden group is not drawn, and its group gives up its
    /// place; see `Workspace::set_group_hidden`.
    fn visible(&self, _cx: &App) -> bool {
        !self.hidden
    }
}

impl ComponentPanel for ChosenPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match self.added(cx) {
            Some(added) if !added.is_empty() => format!("chosen ({})", added.len()),
            _ => "chosen".to_string(),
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

impl Render for ChosenPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &Settings::get(cx).theme;
        let (background, text, muted, hover) = (
            theme.pane_background,
            theme.files_text,
            theme.files_text_muted,
            theme.files_selection,
        );
        let said = |what: String| {
            div()
                .p(px(8.0))
                .text_color(rgb(muted))
                .child(what)
                .into_any_element()
        };
        let body = match self.added(cx) {
            None => said(
                "Nothing is being chosen: this lists what `termfiles pick --multiple` adds".into(),
            ),
            Some(added) if added.is_empty() => {
                let add = shortcut::named_with_keys("Add", &PickerAdd, window);
                said(format!("Nothing added yet: {add} puts the selection here"))
            }
            Some(added) => div()
                .flex()
                .flex_col()
                .child(self.header(added.len(), muted, hover, cx))
                .children(
                    added
                        .iter()
                        .enumerate()
                        .map(|(ix, path)| self.row(ix, path, (muted, hover), cx)),
                )
                .into_any_element(),
        };
        div()
            .id("chosen")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(background))
            .text_color(rgb(text))
            .text_sm()
            .child(body)
    }
}

impl ChosenPanel {
    /// How many were added, and Clear.
    fn header(
        &self,
        count: usize,
        muted: u32,
        hover: u32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let said = match count {
            1 => "1 added".to_string(),
            count => format!("{count} added"),
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.0))
            .py(px(2.0))
            .text_color(rgb(muted))
            .child(div().flex_1().child(said))
            .child(
                control("chosen-clear", "Clear", muted, hover).on_click(cx.listener(
                    |panel, _, window, cx| {
                        panel.on_workspace(
                            cx,
                            |workspace, _, cx| workspace.clear_added(cx),
                            window,
                        );
                    },
                )),
            )
    }

    /// One added: its name and folder, shown in the file pane by a click,
    /// and its Remove.
    fn row(
        &self,
        ix: usize,
        path: &Path,
        (muted, hover): (u32, u32),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let folder = path.parent().map(home_relative).unwrap_or_default();
        let (shown, removed) = (path.to_path_buf(), path.to_path_buf());
        div()
            .id(SharedString::from(format!("chosen-{ix}")))
            .debug_selector(move || format!("chosen-{ix}"))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(2.0))
            .cursor_pointer()
            .hover(move |style| style.bg(rgb(hover)))
            .on_click(cx.listener(move |panel, _, window, cx| {
                let path = shown.clone();
                panel.on_workspace(
                    cx,
                    move |workspace, window, cx| workspace.show_added(&path, window, cx),
                    window,
                );
            }))
            .child(div().flex_none().child(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(muted))
                    .child(folder),
            )
            .child(
                control(
                    SharedString::from(format!("chosen-remove-{ix}")),
                    "Remove",
                    muted,
                    hover,
                )
                .debug_selector(move || format!("chosen-remove-{ix}"))
                .on_click(cx.listener(move |panel, _, window, cx| {
                    // Not the row's click, which shows it.
                    cx.stop_propagation();
                    let path = removed.clone();
                    panel.on_workspace(
                        cx,
                        move |workspace, _, cx| workspace.remove_added(&path, cx),
                        window,
                    );
                })),
            )
    }
}

/// A small text button, as the file log's Undo.
fn control(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    muted: u32,
    hover: u32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_none()
        .px(px(6.0))
        .rounded(px(4.0))
        .text_color(rgb(muted))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(hover)))
        .child(label)
}

impl WindowPanel for ChosenPanel {
    fn hidden(&self) -> bool {
        self.hidden
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    fn kind_label(&self, _cx: &App) -> String {
        "Chosen".to_string()
    }

    fn floating_title(&self, _cx: &App) -> String {
        "chosen".to_string()
    }

    fn layout_pane(&self, _cx: &App) -> Option<layout::Pane> {
        Some(layout::Pane::Chosen)
    }
}
