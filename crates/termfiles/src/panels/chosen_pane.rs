//! A pane listing what has been added to be chosen, while termfiles is a
//! file chooser of many (`termfiles pick --multiple`; see
//! [`super::picker`]): each with Remove, and Clear for them all. A click on
//! one shows it in the file pane last used. The pane itself is
//! `termfiles-chosen-ui`'s; this makes it a dock panel, asking the workspace's
//! picker.
//!
//! `pick --multiple` opens one beside the file pane. It is in no directory
//! and follows none, like the file log; a layout places one with
//! `chosen = {}`, and Picker: Open Chosen Pane (`picker::OpenChosen`) opens
//! one. Outside a pick of many it says there is nothing to choose.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Subscription,
    WeakEntity, Window, div,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use termfiles_chosen_protocol::{Command, State};
use termfiles_chosen_ui::{ChosenPane, ChosenStyle, SendCommand};

use crate::actions::picker::Add as PickerAdd;
use crate::layout;
use crate::shortcut;

use super::chrome::docked_title_suffix;
use super::panel::WindowPanel;
use super::workspace::Workspace;

pub struct ChosenPanel {
    pub(super) pane: Entity<ChosenPane>,
    pub(super) focus: FocusHandle,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// Whose picker it lists, and for its title bar to tell whether its
    /// group is immutable.
    pub(super) workspace: WeakEntity<Workspace>,
    /// Shows the pane what was added as the workspace changes.
    _workspace: Option<Subscription>,
    /// Draws it again as the pane changes: it is drawn as part of this
    /// panel.
    _redraws: Subscription,
}

impl ChosenPanel {
    /// A pane listing what `workspace`'s picker has added.
    pub(super) fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        let weak = workspace.downgrade();
        let send: SendCommand = Rc::new(move |command, window, cx| {
            let workspace = weak.clone();
            // What the workspace does may read this pane.
            window.defer(cx, move |window, cx| {
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| match command {
                        Command::Clear => workspace.clear_added(cx),
                        Command::Remove(path) => workspace.remove_added(&path, cx),
                        Command::Show(path) => workspace.show_added(&path, window, cx),
                    });
                }
            });
        });
        let pane = cx.new(|_| ChosenPane::new(send));
        let redraws = cx.observe(&pane, |_, _, cx| cx.notify());
        let mut panel = Self {
            pane,
            focus: cx.focus_handle(),
            hidden: false,
            workspace: workspace.downgrade(),
            _workspace: None,
            _redraws: redraws,
        };
        panel._workspace = Some(cx.observe(&workspace, |panel, _, cx| panel.refresh(cx)));
        // Not now: the workspace making this panel is being updated, and
        // may not be read until it is done.
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |panel, cx| panel.refresh(cx));
        });
        panel
    }

    /// What was added, or `None` outside a pick of many.
    pub(super) fn added(&self, cx: &App) -> Option<Vec<PathBuf>> {
        let workspace = self.workspace.upgrade()?;
        workspace.read(cx).added_to_choose(cx)
    }

    /// Show the pane what was added now.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let state = State {
            added: self.added(cx).map(Into::into),
        };
        self.pane.update(cx, |pane, cx| pane.show(state, cx));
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
            &crate::settings::get(cx).theme,
        ))
    }
}

impl Render for ChosenPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &crate::settings::get(cx).theme;
        let style = ChosenStyle {
            background: theme.pane_background,
            text: theme.files_text,
            muted: theme.files_text_muted,
            hover: theme.files_selection,
        };
        let add = shortcut::named_with_keys("Add", &PickerAdd, window);
        self.pane.update(cx, |pane, _| pane.set_look(style, add));
        div()
            .track_focus(&self.focus)
            .size_full()
            .child(self.pane.clone())
    }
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
