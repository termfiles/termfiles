//! Which pane, or which group, an action acts on: the one a button or a menu
//! was used on, the one with the keyboard, or one a keymap row's `args`
//! names (see [`PaneTarget`], [`GroupTarget`]).
//!
//! A pane is named by the layout it was built from (a tab's `name`), and
//! keeps that name for as long as it is open; a saved layout gives it the
//! same name again. A group's name is its layout's `name` too.
//!
//! What names nothing there is now (no pane of that name, a group hidden or
//! with no tab, a floating pane asked for its group) says so in a notice, and
//! the action does nothing.

use gpui::{App, Context, EntityId, SharedString, Window};
use gpui_kit::component::dock::{NodeId, PanelId};

use crate::actions::workspace::{GroupTarget, PaneTarget};

use super::docking::active_panel_of;
use super::panel::Panel;
use super::workspace::Workspace;

/// The names a layout gave its panes, by the panel each was given to.
#[derive(Default)]
pub(super) struct PaneNames(Vec<(SharedString, EntityId)>);

impl PaneNames {
    pub(super) fn new(names: &[(String, EntityId)]) -> Self {
        Self(
            names
                .iter()
                .map(|(name, panel)| (SharedString::from(name.clone()), *panel))
                .collect(),
        )
    }

    /// The panel named `name`, whether or not it is open still.
    pub(super) fn panel(&self, name: &str) -> Option<EntityId> {
        self.0
            .iter()
            .find(|(each, _)| each.as_ref() == name)
            .map(|(_, panel)| *panel)
    }

    /// The name `panel` was given, if any.
    pub(super) fn name_of(&self, panel: EntityId) -> Option<&SharedString> {
        self.0
            .iter()
            .find(|(_, each)| *each == panel)
            .map(|(name, _)| name)
    }
}

impl Workspace {
    /// The pane with the keyboard, docked or floating.
    pub(super) fn focused_panel(&self, window: &Window, cx: &App) -> Option<Panel> {
        self.all_panels(cx)
            .into_iter()
            .find(|panel| panel.focus(cx).contains_focused(window, cx))
    }

    /// The pane `target` names, or why there is none.
    fn find_pane(
        &self,
        target: &PaneTarget,
        window: &Window,
        cx: &App,
    ) -> Result<EntityId, String> {
        match target {
            PaneTarget::Panel(panel) => Ok(*panel),
            PaneTarget::Focused => self
                .focused_panel(window, cx)
                .map(|panel| panel.id())
                .ok_or_else(|| "no pane has the keyboard".to_string()),
            PaneTarget::Named(name) => self
                .pane_names
                .panel(name)
                .filter(|panel| self.all_panels(cx).iter().any(|each| each.id() == *panel))
                .ok_or_else(|| format!("no pane is named {name:?}")),
            PaneTarget::ShownIn(name) => {
                let group = self
                    .named_group(name, cx)
                    .ok_or_else(|| format!("no tab group is named {name:?}"))?;
                if group.hidden {
                    return Err(format!("the group {name:?} is hidden"));
                }
                active_panel_of(self.dock.read(cx), group.node)
                    .filter(|panel| !self.is_empty_panel(*panel, cx))
                    .and_then(|panel| self.docked_panel(panel, cx))
                    .map(|panel| panel.id())
                    .ok_or_else(|| format!("the group {name:?} has no tab"))
            }
        }
    }

    /// The pane `target` names; when there is none, a notice says why.
    pub(super) fn pane_target(
        &mut self,
        target: &PaneTarget,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        match self.find_pane(target, window, cx) {
            Ok(panel) => Some(panel),
            Err(why) => {
                let _ = self.show_notice(Err(why), cx);
                None
            }
        }
    }

    /// The group `target` names, or why there is none.
    fn find_group(
        &self,
        target: &GroupTarget,
        window: &Window,
        cx: &App,
    ) -> Result<NodeId, String> {
        match target {
            GroupTarget::Node(node) => Ok(*node),
            GroupTarget::Named(name) => self
                .named_group(name, cx)
                .map(|group| group.node)
                .ok_or_else(|| format!("no tab group is named {name:?}")),
            GroupTarget::Focused => {
                let panel = self
                    .focused_panel(window, cx)
                    .ok_or_else(|| "no pane has the keyboard".to_string())?;
                self.group_of(PanelId::from(panel.id()), cx)
                    .ok_or_else(|| "the pane with the keyboard floats, in no group".to_string())
            }
        }
    }

    /// The group `target` names; when there is none, a notice says why.
    pub(super) fn group_target(
        &mut self,
        target: &GroupTarget,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<NodeId> {
        match self.find_group(target, window, cx) {
            Ok(node) => Some(node),
            Err(why) => {
                let _ = self.show_notice(Err(why), cx);
                None
            }
        }
    }
}
