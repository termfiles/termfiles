//! What a kept tab group shows while it has no tabs.
//!
//! The dock removes a tab group the moment its last panel goes, and has no
//! way to keep one (gpui-base 0.7.3). So a group a layout keeps holds an
//! [`EmptyPanel`] whenever it would otherwise be empty, put there before its
//! last tab leaves and taken away again once a tab arrives (see
//! `Workspace::hold_group` and `Workspace::tidy_kept`). It is a panel only to
//! the dock: it is not saved in a layout, cannot be closed, floated or
//! dragged, and every list of panes leaves it out.

use gpui::prelude::*;
use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render, SharedString,
    WeakEntity, Window, div, rgb,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};

use crate::layout;
use crate::settings::Settings;

use super::chrome::empty_title_suffix;
use super::panel::WindowPanel;
use super::workspace::Workspace;

pub struct EmptyPanel {
    focus: FocusHandle,
    /// The group's name, for the title; `None` for an unnamed one.
    pub(super) group: Option<SharedString>,
    /// In a hidden group, and so not drawn.
    pub(super) hidden: bool,
    /// For its title bar to tell whether its group is immutable.
    workspace: WeakEntity<Workspace>,
}

impl EmptyPanel {
    pub(super) fn new(
        group: Option<SharedString>,
        workspace: WeakEntity<Workspace>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            group,
            hidden: false,
            workspace,
        }
    }
}

impl EventEmitter<PanelEvent> for EmptyPanel {}

impl Focusable for EmptyPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for EmptyPanel {
    fn panel_name(&self) -> &'static str {
        "empty"
    }

    /// A pane in a hidden group is not drawn, and its group gives up its
    /// place; see `Workspace::set_group_hidden`.
    fn visible(&self, _cx: &App) -> bool {
        !self.hidden
    }

    /// Closing it would take the group with it, which is what it is there to
    /// stop.
    fn closable(&self, _cx: &App) -> bool {
        false
    }
}

impl ComponentPanel for EmptyPanel {
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child(match &self.group {
            Some(group) => format!("{group} (empty)"),
            None => "empty".to_string(),
        })
    }

    fn title_suffix(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let locked = super::chrome::locked_group(&self.workspace, cx.entity_id(), cx);
        Some(empty_title_suffix(
            cx.entity_id(),
            locked,
            &Settings::get(cx).theme,
        ))
    }
}

impl Render for EmptyPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &Settings::get(cx).theme;
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(theme.pane_background))
            .text_color(rgb(theme.files_text_muted))
            .child("No tabs here. The + above opens one.")
    }
}

/// A stand-in to the dock and nothing to the user: no layout keeps it (the
/// group it holds is what is kept), and it never floats.
impl WindowPanel for EmptyPanel {
    fn hidden(&self) -> bool {
        self.hidden
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    fn kind_label(&self, _cx: &App) -> String {
        "Pane".to_string()
    }

    fn floating_title(&self, _cx: &App) -> String {
        String::new()
    }

    fn layout_pane(&self, _cx: &App) -> Option<layout::Pane> {
        None
    }
}
