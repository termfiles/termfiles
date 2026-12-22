//! Tab groups a layout names or keeps: keeping one past its last tab, hiding
//! and showing it, opening a pane in it, and what a key binding's condition
//! can ask of it.
//!
//! The dock numbers its groups itself and drops one as soon as it is empty
//! (gpui-base 0.7.3), so a group is known here by the node the dock gave it,
//! and a kept group is held with an [`EmptyPanel`] whenever it has no tabs.

use gpui::{App, AppContext, Context, Entity, EntityId, KeyContext, SharedString, Window};
use gpui_kit::component::dock::{DockArea, NodeId, PaneRef, PanelId};

use crate::actions::context;

use super::super::panel::{PaneKind, Panel};
use super::super::workspace::Workspace;
use super::DropLanding;
use super::docks::tree_of;
use super::empty::EmptyPanel;

/// A tab group a layout named, or keeps when its tabs have all closed.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupInfo {
    pub node: NodeId,
    /// What a key binding finds it by (`workspace::NewTerminalIn`).
    pub name: Option<SharedString>,
    /// Kept when its last tab goes, holding an [`EmptyPanel`] meanwhile.
    pub keep: bool,
    /// Not shown now. See [`Workspace::set_group_hidden`].
    pub hidden: bool,
    /// Hidden whenever it holds only its [`EmptyPanel`]. See
    /// [`Workspace::hide_empty_groups`].
    pub hide_empty: bool,
    /// Its button's icon in the bar (see [`super::super::bar`]).
    pub icon: Option<SharedString>,
    /// Its tabs and its button kept as they are (see [`super::super::immutable`]).
    pub immutable: bool,
}

/// A group as a layout asks for it, before the dock has numbered it.
#[derive(Clone, Debug)]
pub struct PlannedGroup {
    pub name: Option<String>,
    pub keep: bool,
    pub hidden: bool,
    pub hide_empty: bool,
    pub icon: Option<String>,
    pub immutable: bool,
}

/// The groups a layout named or keeps, while the dock has them, and the
/// names of those it no longer has, so a key binding's condition on one
/// can still be answered (see [`Workspace::key_context`]).
#[derive(Default)]
pub struct Groups {
    live: Vec<GroupInfo>,
    gone: Vec<SharedString>,
}

impl Groups {
    /// The groups `planned` asks for, as the dock numbered them: each found
    /// by a panel the layout put in it.
    pub fn numbered(
        docks: &[Entity<DockArea>],
        planned: &[(EntityId, PlannedGroup)],
        cx: &App,
    ) -> Self {
        let node_of =
            |panel| { docks.iter() }.find_map(|dock| tree_of(dock, cx)?.find_panel_node(panel));
        let live = planned
            .iter()
            .filter_map(|(panel, planned)| {
                Some(GroupInfo {
                    node: node_of(PanelId::from(*panel))?,
                    name: planned.name.clone().map(SharedString::from),
                    keep: planned.keep,
                    hidden: planned.hidden,
                    hide_empty: planned.hide_empty,
                    icon: planned.icon.clone().map(SharedString::from),
                    immutable: planned.immutable,
                })
            })
            .collect();
        Self {
            live,
            gone: Vec::new(),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &GroupInfo> {
        self.live.iter()
    }

    /// The group the dock numbered `node`.
    pub fn at(&self, node: NodeId) -> Option<&GroupInfo> {
        self.live.iter().find(|group| group.node == node)
    }

    /// Whether the group at `node` is hidden now; one the workspace notes
    /// nothing about is not.
    pub fn is_hidden(&self, node: NodeId) -> bool {
        self.at(node).is_some_and(|group| group.hidden)
    }

    pub fn named(&self, name: &str) -> Option<&GroupInfo> {
        self.live
            .iter()
            .find(|group| group.name.as_deref() == Some(name))
    }

    fn set_hidden(&mut self, node: NodeId, hidden: bool) {
        if let Some(group) = self.live.iter_mut().find(|group| group.node == node) {
            group.hidden = hidden;
        }
    }

    /// What is noted of the group `node`; a group not known here yet is
    /// from now, as the dock numbered it, with nothing set.
    fn entry(&mut self, node: NodeId) -> &mut GroupInfo {
        let ix = match self.live.iter().position(|group| group.node == node) {
            Some(ix) => ix,
            None => {
                self.live.push(GroupInfo {
                    node,
                    name: None,
                    keep: false,
                    hidden: false,
                    hide_empty: false,
                    icon: None,
                    immutable: false,
                });
                self.live.len() - 1
            }
        };
        &mut self.live[ix]
    }

    /// Give the group `node` a button in the bar with `icon`, or with
    /// `None` take its button out.
    pub fn set_icon(&mut self, node: NodeId, icon: Option<SharedString>) {
        self.entry(node).icon = icon;
    }

    /// Make the group `node` immutable, or mutable again.
    pub fn set_immutable(&mut self, node: NodeId, immutable: bool) {
        self.entry(node).immutable = immutable;
    }

    /// Name the group `node`. A gone group's name given again is no longer
    /// gone.
    pub fn set_name(&mut self, node: NodeId, name: SharedString) {
        self.gone.retain(|gone| *gone != name);
        self.entry(node).name = Some(name);
    }

    /// Keep the group `node` when its last tab goes.
    pub fn keep(&mut self, node: NodeId) {
        self.entry(node).keep = true;
    }

    /// The groups `a` and `b` traded their tabs: what is noted of each goes
    /// with its tabs.
    pub fn swap_nodes(&mut self, a: NodeId, b: NodeId) {
        for group in &mut self.live {
            if group.node == a {
                group.node = b;
            } else if group.node == b {
                group.node = a;
            }
        }
    }

    /// The dock numbered groups anew, each pair the number one had and has: what
    /// is noted of each goes with it.
    pub fn renumber(&mut self, renumbered: &[(NodeId, NodeId)]) {
        for group in &mut self.live {
            let now = { renumbered.iter() }.find(|(was, _)| *was == group.node);
            if let Some((_, now)) = now {
                group.node = *now;
            }
        }
    }

    /// Forget the groups `nodes`, which the dock no longer has, keeping
    /// their names.
    fn forget(&mut self, nodes: &[NodeId]) {
        let (gone, live) = std::mem::take(&mut self.live)
            .into_iter()
            .partition(|group| nodes.contains(&group.node));
        self.live = live;
        self.gone
            .extend(gone.into_iter().filter_map(|group: GroupInfo| group.name));
    }
}

impl Workspace {
    /// An empty panel for a kept group named `name`.
    pub fn spawn_empty(name: Option<&str>, cx: &mut Context<Self>) -> Entity<EmptyPanel> {
        let name = name.map(|name| SharedString::from(name.to_string()));
        let workspace = cx.weak_entity();
        cx.new(|cx| EmptyPanel::new(name, workspace, cx))
    }

    /// The panels in the tab group `node`, if the dock still has it.
    pub fn group_contents(&self, node: NodeId, cx: &App) -> Option<Vec<PanelId>> {
        let dock = self.dock_of_node(node, cx)?;
        match tree_of(&dock, cx)?.find_node(node)?.kind() {
            PaneRef::Tabs { panels, .. } => Some(panels.to_vec()),
            PaneRef::Split { .. } => None,
        }
    }

    /// The tab group `panel` is in.
    pub fn group_of(&self, panel: PanelId, cx: &App) -> Option<NodeId> {
        tree_of(&self.dock_of_panel(panel, cx)?, cx)?.find_panel_node(panel)
    }

    pub fn is_empty_panel(&self, panel: PanelId, cx: &App) -> bool {
        self.docked_panel(panel, cx)
            .is_some_and(|panel| panel.is_empty())
    }

    /// How many tabs the group `node` has, its empty panel not counted;
    /// `None` once the dock no longer has it.
    pub fn tab_count(&self, node: NodeId, cx: &App) -> Option<usize> {
        let panels = self.group_contents(node, cx)?;
        Some(
            panels
                .iter()
                .filter(|panel| !self.is_empty_panel(**panel, cx))
                .count(),
        )
    }

    /// Whether the group `node` holds nothing but its empty panel.
    pub fn holds_only_empty(&self, node: NodeId, cx: &App) -> bool {
        self.group_contents(node, cx).is_some_and(|panels| {
            !panels.is_empty() && panels.iter().all(|panel| self.is_empty_panel(*panel, cx))
        })
    }

    /// The group named `name`, while the dock still has it.
    pub fn named_group(&self, name: &str, cx: &App) -> Option<GroupInfo> {
        self.groups
            .named(name)
            .filter(|group| self.group_contents(group.node, cx).is_some())
            .cloned()
    }

    /// `panel` is about to leave its tab group: if that is a kept group and
    /// `panel` its last tab, give the group an empty panel first, so the dock
    /// has something left in it and does not take it away.
    pub fn hold_group(&mut self, panel: PanelId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.group_of(panel, cx) else {
            return;
        };
        let Some(group) = self.groups.at(node).filter(|group| group.keep) else {
            return;
        };
        if self.group_contents(node, cx).as_deref() != Some(&[panel][..])
            || self.is_empty_panel(panel, cx)
        {
            return;
        }
        let empty = Self::spawn_empty(group.name.as_deref(), cx);
        // A hidden group's stand-in is hidden with it.
        empty.update(cx, |empty, _| empty.hidden = group.hidden);
        let landing = DropLanding {
            node,
            placement: None,
        };
        self.insert_docked(Panel::Empty(empty).handle(), Some(landing), window, cx);
    }

    /// After the dock's layout changed: a kept group that has tabs again
    /// gives up its empty panel, a group the dock no longer has is
    /// forgotten, and one that hides when empty and now is, hidden.
    pub fn tidy_kept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut gone = Vec::new();
        let mut spare = Vec::new();
        for group in self.groups.iter() {
            let Some(panels) = self.group_contents(group.node, cx) else {
                gone.push(group.node);
                continue;
            };
            let (empties, tabs): (Vec<PanelId>, Vec<PanelId>) = panels
                .into_iter()
                .partition(|panel| self.is_empty_panel(*panel, cx));
            // The tab on its way out of a drop does not count: it is going.
            if tabs.iter().any(|panel| Some(*panel) != self.drag.leaving) {
                spare.extend(empties);
            }
        }
        self.groups.forget(&gone);
        for panel in spare {
            if let Some(Panel::Empty(empty)) = self.docked_panel(panel, cx) {
                self.remove_empty(empty, window, cx);
            }
        }
        self.hide_empty_groups(window, cx);
    }

    /// A group that hides when empty (`hide-empty`) is hidden while it holds
    /// nothing but its empty panel. Nothing shows it again by itself: a tab
    /// opened in it stays hidden with it, until a key shows the group; and a
    /// key does not show it while it is empty (see [`Self::toggle_group`]).
    ///
    /// A tab still on its way out of a drop counts as being there, so the
    /// group is hidden only once it has been removed; hiding it sooner would hide the
    /// tab with it.
    pub fn hide_empty_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let empty: Vec<NodeId> = self
            .groups
            .iter()
            .filter(|group| group.hide_empty && !group.hidden)
            .filter(|group| self.holds_only_empty(group.node, cx))
            .map(|group| group.node)
            .collect();
        for node in empty {
            self.set_group_hidden(node, true, window, cx);
        }
    }

    /// Hide the tab group `node`, or show it again. Its panes go on as they
    /// were, only not drawn, and a hidden group gives up its place to the
    /// groups beside it, which the dock gives back when it is shown.
    ///
    /// Focus follows: hiding the group that has it moves it back to
    /// the pane that had it before it went into the group (the one focused
    /// most recently outside), and showing a group gives it to the tab the
    /// group shows, since a group is shown to be used.
    pub fn set_group_hidden(
        &mut self,
        node: NodeId,
        hidden: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ids) = self.group_contents(node, cx) else {
            return;
        };
        let panels: Vec<Panel> = ids
            .iter()
            .filter_map(|panel| self.docked_panel(*panel, cx))
            .collect();
        let had_focus = panels
            .iter()
            .any(|panel| panel.focus(cx).contains_focused(window, cx));
        for panel in &panels {
            panel.set_hidden(hidden, cx);
        }
        self.groups.set_hidden(node, hidden);
        self.refresh_combined(cx);
        self.fit_combined(window, cx);
        self.note_locked(cx);
        if let Some(dock) = self.dock_of_node(node, cx) {
            dock.update(cx, |_, cx| cx.notify());
        }

        if !hidden {
            let shown = { self.shown_in(node, cx) }.and_then(|panel| self.docked_panel(panel, cx));
            if let Some(shown) = shown {
                self.focus_panel(&shown, window, cx);
            }
        } else if had_focus || window.focused(cx).is_none() {
            self.focus_a_shown_panel(&ids, window, cx);
        }
        cx.notify();
    }

    /// Give focus to the pane focused most recently that is still in view and
    /// not one of `leaving`, or failing that, any in view. With none in view,
    /// one in a tab behind another is brought to the front.
    fn focus_a_shown_panel(
        &mut self,
        leaving: &[PanelId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let left: Vec<Panel> = { self.all_panels(cx).into_iter() }
            .filter(|panel| !leaving.contains(&PanelId::from(panel.id())))
            .filter(|panel| !self.is_pane_hidden(panel, cx))
            .collect();
        let in_view = self.shown_panes(&self.groups_in_view(cx), cx);
        let shown: Vec<Panel> = { left.iter() }
            .filter(|panel| {
                self.floating_index(panel.id()).is_some()
                    || in_view.iter().any(|shown| shown.id() == panel.id())
            })
            .cloned()
            .collect();
        let shown = if shown.is_empty() { left } else { shown };
        let previous = self
            .feeds
            .most_recent(|id| shown.iter().any(|panel| panel.id() == id));
        let target = previous
            .and_then(|id| shown.iter().find(|panel| panel.id() == id))
            .or(shown.first())
            .cloned();
        if let Some(target) = target {
            self.focus_panel(&target, window, cx);
        }
    }

    /// Whether the group `node` fills its dock.
    pub fn is_zoomed(&self, node: NodeId, cx: &App) -> bool {
        self.dock_of_node(node, cx)
            .is_some_and(|dock| dock.read(cx).zoomed_group() == Some(node))
    }

    /// Fill the dock with the group `node`, or, if it does, put it back among
    /// the others: what the zoom in its bar's menu does, for a group that has
    /// no bar (`[theme.title] hide-alone`).
    pub fn toggle_zoom(&mut self, node: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dock) = self.dock_of_node(node, cx) else {
            return;
        };
        dock.update(cx, |dock, cx| {
            if dock.zoomed_group() == Some(node) {
                dock.set_zoomed_out(window, cx)
            } else {
                dock.set_zoomed_in(node, window, cx)
            }
        });
    }

    /// Hide the group named `name` if it is shown, show it if it is hidden.
    /// A group that hides when empty is not shown while it is: there is
    /// nothing in it to show. A name no group has does nothing, and reports it
    /// in a notice.
    pub fn toggle_group(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = self.named_group(name, cx) else {
            let _ = self.show_notice(Err(format!("no tab group is named {name:?}")), cx);
            return;
        };
        self.toggle_group_info(&group, window, cx);
    }

    /// Open a pane of `kind` as a tab in the group named `name`, and give it
    /// focus. In a hidden group the pane is hidden with it, and
    /// focus stays where it is: opening a pane there does not show the
    /// group, which a key can do as a next step (`actions`, with
    /// `workspace::ToggleGroup`). A name no group has does nothing, and says
    /// so in a notice.
    pub fn open_in_group(
        &mut self,
        name: &str,
        kind: PaneKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.named_group(name, cx) else {
            let _ = self.show_notice(Err(format!("no tab group is named {name:?}")), cx);
            return;
        };
        if self.is_immutable(group.node, cx) {
            self.refuse_immutable(cx);
            return;
        }
        let panel = Self::spawn(kind, self.new_panel_dir(cx), window, cx);
        // The dock draws a group while any pane in it is visible.
        panel.set_hidden(group.hidden, cx);
        let landing = DropLanding {
            node: group.node,
            placement: None,
        };
        self.insert_docked(panel.handle(), Some(landing), window, cx);
        if !group.hidden {
            self.focus_panel(&panel, window, cx);
        }
    }

    /// The window's key context: `Workspace`, and for each group the layout
    /// named, what a key binding can make itself depend on, `side` here, as
    /// a condition writes it:
    ///
    /// - `side.tabs`: how many tabs it has, its empty panel not counted, so
    ///   `side.tabs == 2`;
    /// - `side.empty` when it has none, and `side.gone` as well once the
    ///   dock no longer has it (an unkept group whose last tab went);
    /// - `side.hidden` or `side.shown`.
    ///
    /// gpui takes no `.` in a name, so the context holds them as
    /// `side-tabs` and so on, which is what the keymap hands gpui for what
    /// a condition writes (see `crate::keymap`).
    ///
    /// Asked at every render, so a binding sees the window as it is now.
    pub fn key_context(&self, cx: &App) -> KeyContext {
        let mut keys = KeyContext::default();
        keys.add(context::WORKSPACE);
        if self.picker.is_some() {
            keys.add(context::PICKING);
        }
        if self.is_editing() {
            keys.add(context::EDITING);
        }
        let mut set = |name: &str, tabs: usize, state: &str| {
            keys.set(format!("{name}-tabs"), tabs.to_string());
            if tabs == 0 {
                keys.add(format!("{name}-empty"));
            }
            keys.add(format!("{name}-{state}"));
        };
        for group in self.groups.iter() {
            let Some(name) = &group.name else {
                continue;
            };
            match self.tab_count(group.node, cx) {
                Some(tabs) => set(name, tabs, if group.hidden { "hidden" } else { "shown" }),
                // Gone, though the dock's word of it has not come yet.
                None => set(name, 0, "gone"),
            }
        }
        for name in &self.groups.gone {
            set(name, 0, "gone");
        }
        keys
    }
}
