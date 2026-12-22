//! Duplicating a combined tab (see [`super::combined`]) with every pane in it.
//!
//! Each pane is copied as a split copies one: in its directory, showing its
//! rows as it does. What the panes in the tab have between them, their feeds,
//! links and attachments, the copies have between themselves, so that the copy
//! works by itself; to panes outside, a copy is as a split's new pane is.

use std::collections::HashMap;

use gpui::{App, Context, Entity, EntityId, Window};
use gpui_kit::component::dock::{InsertTarget, NodeId, PanelId};

use super::super::link::{Member, join};
use super::super::panel::Panel;
use super::super::workspace::Workspace;
use super::combined::CombinedPanel;
use super::docks::tree_of;
use super::{DropLanding, panels_of, tab_groups};

/// The panes copied, each with its copy.
type Copies = Vec<(Panel, Panel)>;

impl Workspace {
    /// Whether the combined tab the group `node` is in can be duplicated: a
    /// pane outside that feeds several at once would feed the copies too, and
    /// must not (see [`Feeds::can_split`](super::super::feeds::Feeds::can_split)).
    pub fn can_duplicate(&self, node: NodeId, cx: &App) -> bool {
        let Some(combined) = self.around_group(node, cx).into_iter().next() else {
            return false;
        };
        let panes: Vec<EntityId> = { self.panes_in(&combined.read(cx).dock, cx).into_iter() }
            .map(|pane| pane.id())
            .collect();
        let outer = self.group_of(PanelId::from(combined.entity_id()), cx);
        self.feeds.can_copy(&panes) && outer.is_some_and(|outer| !self.is_immutable(outer, cx))
    }

    /// Open a copy of the innermost combined tab that the group `node` is in,
    /// as the tab after it, and give it focus.
    pub fn duplicate_combined(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(combined) = self.around_group(node, cx).into_iter().next() else {
            let error = "The group is not in a combined tab";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        };
        let id = PanelId::from(combined.entity_id());
        let Some(outer) = self.group_of(id, cx) else {
            let error = "The combined tab floats: dock it to duplicate it";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        };
        if self.is_immutable(outer, cx) {
            self.refuse_immutable(cx);
            return;
        }
        if !self.can_duplicate(node, cx) {
            let error = "A pane outside the tab feeds several panes at once, one of them in it";
            let _ = self.show_notice(Err(error.into()), cx);
            return;
        }

        let mut copies = Copies::new();
        let copy = self.copy_of(&combined, &mut copies, window, cx);
        self.join_copies(&copies, cx);

        let tabs = self.group_contents(outer, cx).unwrap_or_default();
        let ix = { tabs.iter() }.position(|tab| *tab == id).map(|ix| ix + 1);
        let landing = DropLanding {
            node: outer,
            placement: None,
        };
        let handle = Panel::Combined(copy.clone()).handle();
        self.insert_docked(handle, Some(landing), window, cx);
        let target = InsertTarget::Tabs {
            node: outer,
            ix,
            activate: true,
        };
        self.move_docked(PanelId::from(copy.entity_id()), target, window, cx);
        self.keep_as_copied(&combined, &copy, cx);
        self.refresh_combined(cx);
        let front = { combined.read(cx).front.as_ref() }.map(Panel::id);
        let front = { copies.iter() }
            .find(|(pane, _)| Some(pane.id()) == front)
            .or(copies.first())
            .map(|(_, copy)| copy.clone());
        if let Some(front) = front {
            self.focus_panel(&front, window, cx);
        }
        cx.notify();
    }

    /// A copy of `combined`, with a copy of each pane in it, noted in `copies`.
    /// Its groups are all shown: with no names or icons of their own, since
    /// those are the first's, nothing could show a hidden one.
    fn copy_of(
        &mut self,
        combined: &Entity<CombinedPanel>,
        copies: &mut Copies,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<CombinedPanel> {
        let dock = combined.read(cx).dock.clone();
        let drawn = tree_of(&dock, cx)
            .and_then(|tree| self.dock_shared.bounds(tree.root().id()))
            .map(|drawn| (f32::from(drawn.size.width), f32::from(drawn.size.height)));
        let extent = drawn.unwrap_or(combined.read(cx).planned);
        let mut panels = HashMap::new();
        for panel in panels_of(dock.read(cx)) {
            let copy = match &panel {
                Panel::Combined(inner) => Panel::Combined(self.copy_of(inner, copies, window, cx)),
                Panel::Empty(_) => Panel::Empty(Self::spawn_empty(None, cx)),
                pane => {
                    let Some(copy) = self.pane_like(pane, window, cx) else {
                        continue;
                    };
                    copies.push((panel.clone(), copy.clone()));
                    copy
                }
            };
            panels.insert(PanelId::from(panel.id()), copy);
        }
        let copy = self.new_combined(extent, window, cx);
        self.fill_combined(&copy, &dock, &panels, window, cx);
        copy
    }

    /// Have the copies' feeds, links and attachments be to each other as those
    /// of the panes they are copies of are.
    fn join_copies(&mut self, copies: &Copies, cx: &mut Context<Self>) {
        let ids: Vec<(EntityId, EntityId)> = { copies.iter() }
            .map(|(pane, copy)| (pane.id(), copy.id()))
            .collect();
        self.feeds.copy(&ids);
        self.attachments.copy(&ids);
        // The first copy met of each link, which the others join.
        let mut linked: HashMap<u32, Member> = HashMap::new();
        for (pane, copy) in copies {
            let link = pane.member().and_then(|member| member.link_id(cx));
            let (Some(link), Some(copy)) = (link, copy.member()) else {
                continue;
            };
            match linked.get(&link) {
                Some(with) => join(with.clone(), copy, cx),
                None => {
                    linked.insert(link, copy);
                }
            }
        }
    }

    /// Keep each group of `copy` whose first in `combined` is kept.
    fn keep_as_copied(
        &mut self,
        combined: &Entity<CombinedPanel>,
        copy: &Entity<CombinedPanel>,
        cx: &App,
    ) {
        let groups = |combined: &Entity<CombinedPanel>| tab_groups(combined.read(cx).dock.read(cx));
        for (node, copied) in groups(combined).into_iter().zip(groups(copy)) {
            if self.groups.at(node).is_some_and(|group| group.keep) {
                self.groups.keep(copied);
            }
        }
        let inner = |combined: &Entity<CombinedPanel>| {
            { panels_of(combined.read(cx).dock.read(cx)).into_iter() }
                .filter_map(|panel| match panel {
                    Panel::Combined(inner) => Some(inner),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for (inner, copied) in inner(combined).iter().zip(&inner(copy)) {
            self.keep_as_copied(inner, copied, cx);
        }
    }
}
