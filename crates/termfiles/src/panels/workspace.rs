//! The window's contents: the dock, and what is drawn over it (the floating
//! panels, the palette, the notice, a wide drop); building it from a layout,
//! opening, splitting and closing panels, and the drags that move them.
//! What it does in parts of its own is in the modules beside this one:
//! [`super::spawn`] builds panels, [`super::floating`] floats them,
//! [`super::prompts`] asks through the palette, and [`super::messages`]
//! answers `termfiles msg`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyView, App, Bounds, Context, DragMoveEvent, Entity, EntityId, IntoElement, MouseUpEvent,
    Pixels, Render, WeakEntity, Window, canvas, div, fill, px,
};
use gpui_kit::base::Placement;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::dock::{
    AnyDrag, BasePanelView, DockArea, DockEvent, DockLayout, DockPlacement, DragPanel,
    InsertTarget, NodeId, PaneRef, PanelId, panel_handle,
};

use termfiles_files::home_dir;

use crate::actions::context;
use crate::actions::workspace::{
    AttachTo, ClosePanel, FloatPanel, NewFiles, NewFilesIn, NewFilesTab, NewTerminal,
    NewTerminalIn, NewTerminalTab, OpenCommandPalette, OpenLinkedFiles, OpenLinkedTerminal,
    RunSteps, SaveLayout, SaveLayoutAs, SendMovesTo, SplitPane, Step, ToggleGroup,
};
use crate::layout;
use crate::palette::Palette;
use crate::settings::Settings;

use super::attach::Attachments;
use super::chrome::dock_area;
use super::file_ops::FileClipboard;
use super::files::{FilesMoved, FilesPanel};
use super::floating::{FloatingDrag, FloatingPanel, floating_panel};
use super::groups::{Groups, PlannedGroup};
use super::link::{Member, join};
use super::notice::Notice;
use super::panel::{Panel, PanelKind};
use super::prompts::{Pick, PickFor};
use super::saving::Saving;
use super::sends::Sends;
use super::shares::{Shares, heir_of};
use super::terminal::{TerminalMoved, TerminalPanel};
use super::wide_drop::{DropZones, WideDrop, wide_drop};

/// Where a panel should go in the dock: a tab group, plus the edge of it to
/// split off, or no edge to merge in as another tab.
///
/// The workspace's own copy of the dock's `DropTarget`, whose constructor is
/// the dock's to call — this way placement can be tested without a drag.
#[derive(Clone, Copy)]
pub(super) struct DropLanding {
    pub(super) node: NodeId,
    pub(super) placement: Option<Placement>,
}

/// What building a layout collects on the way: the first panel of each
/// kind, in reading order (the keyboard starts on one of them, and new
/// panels start in the file pane's directory), and the panes the layout
/// links, by link name, to be joined once all are built.
#[derive(Default)]
struct Built {
    files: Option<Entity<FilesPanel>>,
    terminal: Option<Entity<TerminalPanel>>,
    links: Vec<(String, Member)>,
    /// Each named pane, and each pane's `attached-to`, by name: put
    /// together once every pane is built, since a pane can name one after it.
    names: Vec<(String, EntityId)>,
    attached: Vec<(EntityId, String)>,
    /// Each pane's `sends-to`, by name, and the panes that send to the last
    /// focused only.
    sends: Vec<(EntityId, String)>,
    last_focused_only: Vec<EntityId>,
    /// The groups the layout named or keeps, each by a panel in it: the
    /// dock numbers its groups itself, so a group is found by its panel
    /// once the dock has been built.
    groups: Vec<(EntityId, PlannedGroup)>,
}

/// The window's contents: a dock with the file pane and one or more terminals,
/// and any panels that have been popped out to float over it.
pub struct Workspace {
    pub(super) dock: Entity<DockArea>,
    /// The file pane the workspace was built with; new panels start in its
    /// directory. Weak, so closing it really drops it — new panels then start
    /// in the home directory.
    pub(super) primary_files: WeakEntity<FilesPanel>,
    /// Panes lifted out of the dock, drawn over it. This list owns them.
    pub(super) floating: Vec<FloatingPanel>,
    /// The command palette, while it is open.
    pub(super) palette: Option<Palette>,
    pub(super) saving: Saving,
    /// The message in the corner, while there is one.
    pub(super) notice: Option<Notice>,
    /// The slots as drawn when a drag was released, until the dock has acted
    /// on the drop. See [`Self::measure_before_drop`].
    pub(super) before_drop: Option<Shares>,
    /// Where the dock's nodes are drawn, which the dock's renderer notes.
    pub(super) drop_zones: DropZones,
    /// The wide drop shown for the drag under way, if the pointer is in one's
    /// band. See [`super::wide_drop`].
    pub(super) wide_drop: Option<(WideDrop, Dragged)>,
    /// Which pane closes with which. See [`super::attach`].
    pub(super) attachments: Attachments,
    /// Which pane sends its moves to which. See [`super::sends`].
    pub(super) sends: Sends,
    /// What the palette is choosing, while it is.
    pub(super) pick: Option<Pick>,
    /// The files copied or cut, to paste. See [`super::file_ops`].
    pub(super) clipboard: Option<FileClipboard>,
    /// The tab groups a layout named or keeps. See [`super::groups`].
    pub(super) groups: Groups,
    /// The docked panel being dragged by its tab, while one is.
    pub(super) dragging: Option<PanelId>,
    /// The tab whose drop is being made, until the drop is done: it is
    /// still in its old group while the dock moves it, which must not count
    /// as that group having a tab. See [`Self::tidy_kept`].
    pub(super) leaving: Option<PanelId>,
}

/// What a drag carries, as far as a wide drop is concerned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Dragged {
    /// A docked panel's tab.
    Docked(PanelId),
    /// A floating panel's title bar, with Shift held to dock it.
    Floating(EntityId),
}

impl Workspace {
    /// A workspace arranged as `layout` says.
    pub fn new(layout: &layout::Node, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut built = Built::default();
        let viewport = window.viewport_size();
        let extent = (f32::from(viewport.width), f32::from(viewport.height));
        let tree = Self::build(layout, extent, &mut built, window, cx);
        link_by_name(std::mem::take(&mut built.links), cx);

        let drop_zones = DropZones::default();
        let dock = dock_area("termfiles", &drop_zones, window, cx);
        dock.update(cx, |dock, cx| dock.set_center(tree, window, cx));
        let groups = Groups::numbered(dock.read(cx), &built.groups);

        // The keyboard starts on the first terminal, or else the first file
        // pane, in reading order.
        let focus = built
            .terminal
            .as_ref()
            .map(|terminal| terminal.read(cx).focus.clone())
            .or_else(|| {
                built
                    .files
                    .as_ref()
                    .map(|files| files.read(cx).focus.clone())
            });
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }

        let mut workspace = Self {
            palette: None,
            saving: Saving::default(),
            notice: None,
            dock,
            primary_files: built
                .files
                .map(|files| files.downgrade())
                .unwrap_or_else(WeakEntity::new_invalid),
            floating: Vec::new(),
            before_drop: None,
            drop_zones,
            wide_drop: None,
            attachments: attachments_by_name(&built.names, &built.attached),
            sends: sends_by_name(&built.names, &built.sends, &built.last_focused_only),
            pick: None,
            clipboard: None,
            groups,
            dragging: None,
            leaving: None,
        };
        workspace.watch_dock(window, cx);
        // Groups the layout hides start hidden, the keyboard going to a
        // pane that is shown.
        let hidden: Vec<NodeId> = workspace
            .groups
            .iter()
            .filter(|group| group.hidden)
            .map(|group| group.node)
            .collect();
        for node in hidden {
            workspace.set_group_hidden(node, true, window, cx);
        }
        // A group that hides when empty and starts empty starts hidden.
        workspace.hide_empty_groups(window, cx);
        workspace
    }

    /// Build one layout node, and every panel in it, as the dock's own tree.
    ///
    /// `extent` is the node's width and height in pixels, which a split's
    /// percentages are shares of. Children without a size share what the
    /// sized ones leave, so a nested split's percentages are of its own
    /// share, not the window's.
    fn build(
        node: &layout::Node,
        extent: (f32, f32),
        built: &mut Built,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DockLayout {
        match node {
            layout::Node::Tabs(layout::Group {
                tabs,
                name,
                keep,
                hidden,
                hide_empty,
            }) => {
                let mut group = DockLayout::tabs();
                // A kept group that starts with no tabs holds an empty
                // panel, as it does whenever its tabs are gone.
                let mut first = None;
                if tabs.is_empty() {
                    let empty = Self::spawn_empty(name.as_deref(), cx);
                    first = Some(empty.entity_id());
                    group = group.panel_view(panel_handle(empty), cx);
                }
                for tab in tabs {
                    // `panel_view` + `panel_handle`, not `panel`: the dock
                    // needs the skin's own presentation handle to draw a
                    // panel's title.
                    let panel = match &tab.pane {
                        layout::Pane::Files { dir, view } => {
                            let files = Self::spawn_files(dir.clone(), window, cx);
                            let view = view.over(Settings::get(cx).files.view);
                            files.update(cx, |files, cx| files.set_view_options(view, cx));
                            built.files.get_or_insert_with(|| files.clone());
                            Panel::Files(files)
                        }
                        layout::Pane::Terminal { dir, shell } => {
                            let terminal = Self::spawn_terminal(dir, shell.as_deref(), window, cx);
                            built.terminal.get_or_insert_with(|| terminal.clone());
                            Panel::Terminal(terminal)
                        }
                    };
                    let id = panel.id();
                    first.get_or_insert(id);
                    if let (Some(name), Some(member)) = (&tab.link, panel.member()) {
                        built.links.push((name.clone(), member));
                    }
                    if let Some(name) = &tab.name {
                        built.names.push((name.clone(), id));
                    }
                    for to in &tab.attached_to {
                        built.attached.push((id, to.clone()));
                    }
                    for to in &tab.sends_to {
                        built.sends.push((id, to.clone()));
                    }
                    if tab.send == layout::Send::LastFocused {
                        built.last_focused_only.push(id);
                    }
                    group = group.panel_view(panel.handle(), cx);
                }
                if (name.is_some() || *keep)
                    && let Some(first) = first
                {
                    let planned = PlannedGroup {
                        name: name.clone(),
                        keep: *keep,
                        hidden: *hidden,
                        hide_empty: *hide_empty,
                    };
                    built.groups.push((first, planned));
                }
                group
            }
            layout::Node::Split { axis, children } => {
                let (along, across) = match axis {
                    layout::Axis::Horizontal => (extent.0, extent.1),
                    layout::Axis::Vertical => (extent.1, extent.0),
                };
                let sizes: Vec<Option<f32>> = children
                    .iter()
                    .map(|(size, _)| size.map(|size| size.resolve(along)))
                    .collect();
                let taken: f32 = sizes.iter().flatten().sum();
                let free = sizes.iter().filter(|size| size.is_none()).count();
                let share = if free == 0 {
                    0.0
                } else {
                    (along - taken).max(0.0) / free as f32
                };

                let mut split = match axis {
                    layout::Axis::Horizontal => DockLayout::h_split(),
                    layout::Axis::Vertical => DockLayout::v_split(),
                };
                for ((_, child), size) in children.iter().zip(sizes) {
                    let length = size.unwrap_or(share);
                    let child_extent = match axis {
                        layout::Axis::Horizontal => (length, across),
                        layout::Axis::Vertical => (across, length),
                    };
                    let child = Self::build(child, child_extent, built, window, cx);
                    split = split.child(child, size.map(px));
                }
                split
            }
        }
    }

    /// Subscribe to the dock's one event type: layout changes and host-owned
    /// drops. Split out so a test that assembles a workspace by hand wires the
    /// same path a real drag travels.
    pub(super) fn watch_dock(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(&self.dock, window, Workspace::on_dock_event)
            .detach();
    }

    /// The directory new panels start in.
    pub(super) fn new_panel_dir(&self, cx: &App) -> PathBuf {
        self.primary_files
            .upgrade()
            .map(|files| files.read(cx).cwd(cx))
            .or_else(home_dir)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Open a pane of `kind`, as a tab in `beside`'s group, or in a group of
    /// its own when there is no `beside` or the dock no longer holds it (it
    /// was closed between the click and the action).
    fn open_new(
        &mut self,
        kind: PanelKind,
        beside: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = Self::spawn(kind, self.new_panel_dir(cx), window, cx);
        let landing = beside.and_then(|beside| self.landing_at(beside, None, cx));
        self.dock.update(cx, |dock, cx| {
            insert_panel(dock, panel.handle(), landing, window, cx);
        });
    }

    /// Every pane in the window, docked (each tab of each group, in reading
    /// order) and then floating.
    pub(super) fn all_panels(&self, cx: &App) -> Vec<Panel> {
        let dock = self.dock.read(cx);
        let mut views = Vec::new();
        if let Some(tree) = dock.layout(DockPlacement::Center) {
            tree.root().walk(&mut |node| {
                if let PaneRef::Tabs { panels, .. } = node.kind() {
                    views.extend(
                        panels
                            .iter()
                            .filter_map(|panel| Some(dock.panel(*panel)?.view())),
                    );
                }
            });
        }
        views.extend(self.floating.iter().map(|floating| floating.handle.view()));
        views
            .into_iter()
            .filter_map(Panel::of)
            // An empty group's stand-in is no pane to the user.
            .filter(|panel| !panel.is_empty())
            .collect()
    }

    /// `from` moved to `dir` itself, or gained the keyboard there: the panes
    /// it sends to follow, as it says (see [`super::sends`]).
    pub(super) fn send_on(&self, from: EntityId, dir: &Path, cx: &mut App) {
        for to in self.sends.receivers(from) {
            if let Some(member) = self.panel(to, cx).and_then(|panel| panel.member()) {
                member.follow(dir, cx);
            }
        }
    }

    /// A terminal's shell moved by itself: its link and the panes it sends
    /// to follow.
    pub(super) fn on_terminal_moved(
        &mut self,
        terminal: &Entity<TerminalPanel>,
        TerminalMoved(dir): &TerminalMoved,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(link) = terminal.read(cx).link.clone() {
            link.pass_on(terminal.entity_id(), dir, cx);
        }
        self.send_on(terminal.entity_id(), dir, cx);
    }

    /// A file pane moved by itself: its link and the panes it sends to follow.
    pub(super) fn on_files_moved(
        &mut self,
        files: &Entity<FilesPanel>,
        FilesMoved(dir): &FilesMoved,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(link) = files.read(cx).link.clone() {
            link.pass_on(files.entity_id(), dir, cx);
        }
        self.send_on(files.entity_id(), dir, cx);
    }

    /// Open a pane of `kind` in `source`'s link group, in its directory,
    /// beside it.
    fn open_linked(
        &mut self,
        kind: PanelKind,
        source: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(with) = self.panel(source, cx).and_then(|panel| panel.member()) else {
            return;
        };
        let dir = with.dir(cx).unwrap_or_else(|| self.new_panel_dir(cx));
        let panel = Self::spawn(kind, dir, window, cx);
        if let Some(member) = panel.member() {
            join(with, member, cx);
        }
        self.open_beside(panel.handle(), source, window, cx);
    }

    /// Whether `pane` can be split: see [`Sends::can_split`].
    pub(super) fn can_split(&self, panel: EntityId) -> bool {
        self.sends.can_split(panel)
    }

    /// Open a pane like `pane`, in its directory, beside it, and have every
    /// pane that sends to `pane` send to the new one too, to the one of the
    /// two focused last, and the new one send where `pane` does (see
    /// [`Sends::split`]). A terminal starts the shell `pane`'s layout named,
    /// if any; a file pane shows its rows as `pane` does (hidden names,
    /// order, columns). Nothing happens when it cannot be split.
    fn split(&mut self, panel: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_split(panel) {
            return;
        }
        let Some(source) = self.panel(panel, cx) else {
            return;
        };
        let dir = source.dir(cx).unwrap_or_else(|| self.new_panel_dir(cx));
        let new = match &source {
            Panel::Terminal(terminal) => {
                let shell = terminal.read(cx).layout_shell.clone();
                Panel::Terminal(Self::spawn_terminal(&dir, shell.as_deref(), window, cx))
            }
            Panel::Files(files) => {
                // The new pane shows its rows as this one does, not as
                // `[files]` starts one.
                let view = files.read(cx).view_options(cx);
                let new = Self::spawn_files(dir, window, cx);
                new.update(cx, |new, cx| new.set_view_options(view, cx));
                Panel::Files(new)
            }
            Panel::Empty(_) => return,
        };
        self.sends.split(panel, new.id());
        self.open_beside(new.handle(), panel, window, cx);
    }

    /// The view of a panel, docked or floating.
    pub(super) fn panel_view(&self, panel: EntityId, cx: &App) -> Option<AnyView> {
        if let Some(handle) = self.dock.read(cx).panel(PanelId::from(panel)) {
            return Some(handle.view());
        }
        self.floating
            .iter()
            .find(|floating| floating.id() == panel)
            .map(|floating| floating.handle.view())
    }

    /// A pane, docked or floating.
    pub(super) fn panel(&self, panel: EntityId, cx: &App) -> Option<Panel> {
        self.panel_view(panel, cx).and_then(Panel::of)
    }

    /// A docked pane.
    pub(super) fn docked_panel(&self, panel: PanelId, cx: &App) -> Option<Panel> {
        Panel::of(self.dock.read(cx).panel(panel)?.view())
    }

    /// Where a panel lands at `panel`: as a tab in its group with no
    /// `placement`, or split off that edge of the group. `None` when the
    /// dock does not hold `panel`.
    fn landing_at(
        &self,
        panel: EntityId,
        placement: Option<Placement>,
        cx: &App,
    ) -> Option<DropLanding> {
        let node = self.group_of(PanelId::from(panel), cx)?;
        Some(DropLanding { node, placement })
    }

    /// Put a new panel in a group of its own right of `beside`'s, or of the
    /// last group when `beside` is not docked.
    pub(super) fn open_beside(
        &mut self,
        handle: Arc<dyn BasePanelView>,
        beside: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let landing = self.landing_at(beside, Some(Placement::Right), cx);
        self.dock.update(cx, |dock, cx| {
            insert_panel(dock, handle, landing, window, cx);
        });
    }

    /// Measure the slots as a drag is released, before the dock acts on it.
    ///
    /// A tab dragged within the dock is moved by the dock alone, which tells
    /// the workspace only afterwards, with a layout event; that event is where
    /// the slots are set right (see [`Shares`]). This runs in the
    /// capture phase, ahead of the drop handlers. A release the dock ignores
    /// sends no event, so the measurement is dropped at the next frame rather
    /// than applied to some later, unrelated edit.
    fn measure_before_drop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            return;
        }
        self.before_drop = Some(Shares::measure(self.dock.read(cx), cx));
        let workspace = cx.weak_entity();
        window.on_next_frame(move |_window, cx| {
            let _ = workspace.update(cx, |workspace, _cx| workspace.before_drop = None);
        });
    }

    /// A drag moved to `at`: show the wide drop there, if there is one, or
    /// stop showing one. `dragged` is `None` for a drag that cannot dock.
    pub(super) fn track_wide_drop(
        &mut self,
        at: gpui::Point<Pixels>,
        dragged: Option<Dragged>,
        cx: &mut Context<Self>,
    ) {
        let wide = dragged.and_then(|dragged| {
            let tree = self.dock.read(cx).layout(DockPlacement::Center)?;
            // A hidden group is not drawn, and the bounds it was last drawn
            // at are not where anything is now.
            let hidden = |node| self.groups.at(node).is_some_and(|group| group.hidden);
            let bounds = |node| {
                (!hidden(node))
                    .then(|| self.drop_zones.bounds(node))
                    .flatten()
            };
            let wide = wide_drop(tree.root(), bounds, at)?;
            Some((wide, dragged))
        });
        if wide != self.wide_drop {
            self.drop_zones.set_wide_shown(wide.is_some());
            self.wide_drop = wide;
            cx.notify();
        }
    }

    /// A mouse button was released, seen in the capture phase, ahead of the
    /// dock's own drop handlers.
    fn on_release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.measure_before_drop(window, cx);
        // A tab dropped anywhere leaves its group: a kept group whose last
        // tab it is holds an empty panel first. The empty panel itself is
        // not dragged anywhere: it is what keeps its group, and nothing else
        // to the user.
        if let Some(panel) = self.dragging.take() {
            if self.is_empty_panel(panel, cx) {
                self.track_wide_drop(Default::default(), None, cx);
                cx.stop_propagation();
                return;
            }
            self.hold_group(panel, window, cx);
            self.leaving = Some(panel);
            // Until the drop is done: once it is, the tab is wherever it
            // went, and counts there like any other.
            let this = cx.weak_entity();
            window.on_next_frame(move |window, cx| {
                let _ = this.update(cx, |workspace, cx| {
                    workspace.leaving = None;
                    workspace.tidy_kept(window, cx);
                });
            });
        }
        // Docking a floating panel asks for Shift at the release too.
        if matches!(self.wide_drop, Some((_, Dragged::Floating(_)))) && !window.modifiers().shift {
            self.track_wide_drop(Default::default(), None, cx);
        }
        // Taken here, ahead of the group under the pointer, which would
        // otherwise split itself.
        if self.drop_wide(window, cx) {
            cx.stop_propagation();
        }
    }

    /// The drag was released over a wide drop: put the panel there, in
    /// place of whatever the group under the pointer would have done.
    /// Whether there was one to take.
    fn drop_wide(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.drop_zones.set_wide_shown(false);
        let Some((wide, dragged)) = self.wide_drop.take() else {
            return false;
        };
        cx.notify();
        match dragged {
            Dragged::Docked(panel) => {
                let target = InsertTarget::Split {
                    node: wide.node,
                    placement: wide.placement,
                    size: None,
                };
                self.dock
                    .update(cx, |dock, cx| dock.move_panel(panel, target, window, cx));
            }
            Dragged::Floating(panel) => {
                let landing = DropLanding {
                    node: wide.node,
                    placement: Some(wide.placement),
                };
                self.dock_panel(panel, landing, window, cx);
            }
        }
        true
    }

    /// Run `steps` in order, each from where the keyboard is, as its key
    /// would, if its condition holds just before it runs.
    ///
    /// A step's action is dispatched for after this one is done, and the
    /// rest are run after that, so each condition is asked once the steps
    /// before it have acted. The window's context is gpui's last drawn one,
    /// which a step may have changed since; so its `Workspace` part is made
    /// anew, from the groups as they are now (see [`Self::key_context`]).
    fn run_steps(
        &mut self,
        mut steps: VecDeque<Step>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(step) = steps.pop_front() else {
            return;
        };
        let holds = step.context.as_ref().is_none_or(|condition| {
            let mut contexts = window.context_stack();
            let now = self.key_context(cx);
            match contexts
                .iter()
                .position(|context| context.contains(context::WORKSPACE))
            {
                Some(ix) => contexts[ix] = now,
                None => contexts.insert(0, now),
            }
            // As a binding matches: at any depth, the context there being
            // the innermost.
            (0..contexts.len()).any(|depth| condition.eval(&contexts[..=depth]))
        });
        if holds {
            window.dispatch_action(step.action, cx);
        }
        if !steps.is_empty() {
            cx.defer_in(window, move |workspace, window, cx| {
                workspace.run_steps(steps, window, cx);
            });
        }
    }

    /// Close one panel, docked or floating.
    ///
    /// A floating panel is not in the dock at all; dropping it from the list is
    /// what closes it. A docked one is closed by the dock, whose layout event
    /// then decides whether the window goes too.
    pub(super) fn remove_panel(
        &mut self,
        panel: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ix) = self.floating_index(panel) {
            self.floating.remove(ix);
            self.close_window_if_empty(window, cx);
            cx.notify();
            return;
        }
        let heir = self.heir_if_focused(PanelId::from(panel), window, cx);
        self.hold_group(PanelId::from(panel), window, cx);
        self.dock.update(cx, |dock, cx| {
            remove_from_dock(dock, panel, window, cx);
        });
        // After the dock's own handoff, which goes by the order groups are
        // listed in rather than by where they are.
        let shown = heir
            .and_then(|node| active_panel_of(self.dock.read(cx), node))
            .and_then(|panel| self.docked_panel(panel, cx));
        if let Some(panel) = shown {
            panel.focus(cx).focus(window, cx);
        }
    }

    /// Where the keyboard goes when `panel` closes, if it has the keyboard
    /// and is the last tab of its group: to the group that takes the space
    /// the group leaves (see [`Shares`]). `None` leaves it to the dock: the
    /// group keeps other tabs, one of which it shows, or nothing else has the
    /// keyboard to lose.
    fn heir_if_focused(&self, panel: PanelId, window: &Window, cx: &App) -> Option<NodeId> {
        let focused = self
            .docked_panel(panel, cx)
            .is_some_and(|panel| panel.focus(cx).contains_focused(window, cx));
        let group = self.group_of(panel, cx)?;
        if !focused || self.tab_count(group, cx) != Some(1) {
            return None;
        }
        let tree = self.dock.read(cx).layout(DockPlacement::Center)?;
        let usable = |node: NodeId| {
            active_panel_of(self.dock.read(cx), node)
                .and_then(|panel| self.docked_panel(panel, cx))
                .is_some_and(|panel| !panel.is_empty() && !panel.hidden(cx))
        };
        heir_of(tree.root(), group, &usable)
    }

    /// Close the window if neither a docked nor a floating panel is left.
    ///
    /// The dock's own `is_empty` counts only panes it draws, so a window
    /// whose every group is hidden would close; what counts here is whether
    /// there is any pane at all.
    pub(super) fn close_window_if_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let docked = tab_groups(self.dock.read(cx)).into_iter().any(|node| {
            self.group_contents(node, cx)
                .is_some_and(|panels| !panels.is_empty())
        });
        if self.floating.is_empty() && !docked {
            window.remove_window();
        }
    }

    /// Something the dock reported: its layout changed, or a floating panel's
    /// drag was released over one of its groups.
    ///
    /// `DragDrop` arrives only for a release over a group, so it is both where
    /// the panel landed and the signal that it landed at all. Docking needs
    /// Shift held at the release — a plain release over the dock is a panel
    /// being moved — and the mouse-up has already set the window's modifiers by
    /// the time this runs. Every event also re-decides the window, since a panel
    /// can leave the dock many ways and only the dock sees all of them.
    fn on_dock_event(
        &mut self,
        _dock: &Entity<DockArea>,
        event: &DockEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, DockEvent::LayoutChanged) {
            if let Some(before) = self.before_drop.take() {
                self.dock
                    .update(cx, |dock, cx| before.restore(dock, window, cx));
            }
            self.tidy_kept(window, cx);
        }
        if let DockEvent::DragDrop { item, target } = event
            && let Some(drag) = item.value().downcast_ref::<FloatingDrag>()
            && window.modifiers().shift
        {
            let landing = DropLanding {
                node: target.node(),
                placement: target.placement(),
            };
            self.dock_panel(drag.panel, landing, window, cx);
        }
        self.close_window_if_empty(window, cx);
    }
}

/// The attachments a layout asked for: each pane's `attached-to` names, as
/// the panes given those names. The layout has made sure each name is one
/// pane's.
fn attachments_by_name(
    names: &[(String, EntityId)],
    attached: &[(EntityId, String)],
) -> Attachments {
    let mut attachments = Attachments::default();
    for (panel, to) in attached {
        if let Some((_, to)) = names.iter().find(|(name, _)| name == to) {
            attachments.attach(*panel, *to);
        }
    }
    attachments
}

/// The sends a layout asked for: each pane's `sends-to` names, as the panes
/// given those names, and the panes whose moves reach the last focused only.
fn sends_by_name(
    names: &[(String, EntityId)],
    sends: &[(EntityId, String)],
    last_focused_only: &[EntityId],
) -> Sends {
    let mut by_name = Sends::default();
    for (from, to) in sends {
        if let Some((_, to)) = names.iter().find(|(name, _)| name == to) {
            by_name.add(*from, *to);
        }
    }
    for from in last_focused_only {
        by_name.set_last_focused_only(*from, true);
    }
    by_name
}

/// Link the panes a layout gave the same link name, each name a group of its
/// own. The layout has made sure no name is on one pane alone.
fn link_by_name(mut named: Vec<(String, Member)>, cx: &mut App) {
    while let Some((name, first)) = named.first().cloned() {
        let (group, rest): (Vec<_>, Vec<_>) =
            named.into_iter().partition(|(each, _)| *each == name);
        named = rest;
        for (_, member) in group.into_iter().skip(1) {
            join(first.clone(), member, cx);
        }
    }
}

/// Take a panel out of the dock, handing back the handle the dock held.
///
/// The dock removes by concrete entity type, so the view is cast to the two
/// kinds this app docks. The dock tells the panel it was removed; whoever
/// keeps the returned handle decides whether the panel lives on.
///
/// When the panel was the last one in its group, the group goes too, and its
/// space goes to its neighbour (see [`Shares`]).
pub(super) fn remove_from_dock(
    dock: &mut DockArea,
    panel: EntityId,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) -> Option<Arc<dyn BasePanelView>> {
    let handle = dock.panel(PanelId::from(panel))?.clone();
    let before = Shares::measure(dock, cx);
    if !Panel::of(handle.view())?.remove_from(dock, window, cx) {
        return None;
    }
    before.restore(dock, window, cx);
    Some(handle)
}

/// Put a panel into the dock: at `landing` (merged into that group, or split
/// off one of its edges), or with no landing in a group of its own right of
/// the last one.
///
/// Two dock calls, because neither does the whole job: `add_panel_view`
/// registers the panel but always merges into the *first* tab group, and
/// `move_panel` places it anywhere but only once the dock holds it.
///
/// `add_panel_view` also activates the panel in the first group, and the move
/// leaves that group's displayed index where the insert put it — so a group
/// the user never touched would switch tabs. What it was displaying is
/// captured first and restored at the end, unless the panel was meant for that
/// very group as a tab.
pub(super) fn insert_panel(
    dock: &mut DockArea,
    handle: Arc<dyn BasePanelView>,
    landing: Option<DropLanding>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let id = handle.panel_id(cx);
    let target = match landing {
        Some(DropLanding {
            node,
            placement: None,
        }) => Some(InsertTarget::Tabs {
            node,
            ix: None,
            activate: true,
        }),
        Some(DropLanding {
            node,
            placement: Some(placement),
        }) => Some(InsertTarget::Split {
            node,
            placement,
            size: None,
        }),
        None => tab_groups(dock).last().map(|&node| InsertTarget::Split {
            node,
            placement: Placement::Right,
            size: None,
        }),
    };

    let first = tab_groups(dock).first().copied();
    let displaced = match (target, first) {
        (Some(InsertTarget::Tabs { node, .. }), Some(first)) if node == first => None,
        (_, Some(first)) => active_panel_of(dock, first),
        (_, None) => None,
    };

    dock.add_panel_view(handle, DockPlacement::Center, None, window, cx);
    if let Some(target) = target {
        dock.move_panel(id, target, window, cx);
    }

    if let (Some(first), Some(displaced)) = (first, displaced)
        && active_panel_of(dock, first) != Some(displaced)
    {
        dock.select_panel(displaced, window, cx);
    }
}

/// Every tab group in the center tree, in pre-order — left-to-right,
/// top-to-bottom, which is also the order `add_panel_view` picks its first from.
pub(super) fn tab_groups(dock: &DockArea) -> Vec<NodeId> {
    let Some(tree) = dock.layout(DockPlacement::Center) else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    tree.root().walk(&mut |node| {
        if matches!(node.kind(), PaneRef::Tabs { .. }) {
            groups.push(node.id());
        }
    });
    groups
}

/// The panel a tab group is displaying.
pub(super) fn active_panel_of(dock: &DockArea, node: NodeId) -> Option<PanelId> {
    let tree = dock.layout(DockPlacement::Center)?;
    match tree.find_node(node)?.kind() {
        PaneRef::Tabs { panels, active_ix } => panels.get(active_ix).copied(),
        PaneRef::Split { .. } => None,
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Built eagerly: the panels borrow `cx` while they are made.
        let floating: Vec<_> = self
            .floating
            .iter()
            .map(|floating| floating_panel(floating, cx))
            .collect();
        let palette = self.render_palette(cx);
        let notice = self.render_notice(cx);
        div()
            .key_context(self.key_context(cx))
            .size_full()
            .capture_any_mouse_up(cx.listener(|workspace, _: &MouseUpEvent, window, cx| {
                workspace.on_release(window, cx);
            }))
            .on_drag_move(cx.listener(
                |workspace, event: &DragMoveEvent<DragPanel>, _window, cx| {
                    let panel = event.drag(cx).panel();
                    workspace.dragging = Some(panel);
                    workspace.track_wide_drop(
                        event.event.position,
                        Some(Dragged::Docked(panel)),
                        cx,
                    );
                },
            ))
            .on_drag_move(
                cx.listener(|workspace, event: &DragMoveEvent<AnyDrag>, window, cx| {
                    let panel = event
                        .drag(cx)
                        .value()
                        .downcast_ref::<FloatingDrag>()
                        .map(|drag| drag.panel)
                        .filter(|_| window.modifiers().shift);
                    workspace.track_wide_drop(
                        event.event.position,
                        panel.map(Dragged::Floating),
                        cx,
                    );
                }),
            )
            .on_action(
                cx.listener(|workspace, _: &OpenCommandPalette, window, cx| {
                    workspace.toggle_palette(window, cx);
                }),
            )
            .on_action(cx.listener(|workspace, _: &NewTerminal, window, cx| {
                workspace.open_new(PanelKind::Terminal, None, window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &SaveLayout, _window, cx| {
                let _ = workspace.save_layout(cx);
            }))
            .on_action(cx.listener(|workspace, _: &SaveLayoutAs, window, cx| {
                workspace.ask_layout_name(window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &NewFiles, window, cx| {
                workspace.open_new(PanelKind::Files, None, window, cx);
            }))
            .on_action(
                cx.listener(|workspace, action: &NewTerminalTab, window, cx| {
                    workspace.open_new(PanelKind::Terminal, Some(action.0), window, cx);
                }),
            )
            .on_action(cx.listener(|workspace, action: &NewFilesTab, window, cx| {
                workspace.open_new(PanelKind::Files, Some(action.0), window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &ClosePanel, window, cx| {
                workspace.remove_panel(action.0, window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &FloatPanel, window, cx| {
                workspace.float_panel(action.0, window, cx);
            }))
            .on_action(
                cx.listener(|workspace, action: &OpenLinkedFiles, window, cx| {
                    workspace.open_linked(PanelKind::Files, action.0, window, cx);
                }),
            )
            .on_action(
                cx.listener(|workspace, action: &OpenLinkedTerminal, window, cx| {
                    workspace.open_linked(PanelKind::Terminal, action.0, window, cx);
                }),
            )
            .on_action(cx.listener(|workspace, action: &AttachTo, window, cx| {
                workspace.ask_panel_pick(PickFor::Attach, action.0, window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &SendMovesTo, window, cx| {
                workspace.ask_panel_pick(PickFor::Send, action.0, window, cx);
            }))
            .on_action(
                cx.listener(|workspace, action: &NewTerminalIn, window, cx| {
                    workspace.open_in_group(&action.group, PanelKind::Terminal, window, cx);
                }),
            )
            .on_action(cx.listener(|workspace, action: &NewFilesIn, window, cx| {
                workspace.open_in_group(&action.group, PanelKind::Files, window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &ToggleGroup, window, cx| {
                workspace.toggle_group(&action.group, window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &RunSteps, window, cx| {
                workspace.run_steps(action.0.iter().cloned().collect(), window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &SplitPane, window, cx| {
                workspace.split(action.0, window, cx);
            }))
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(self.dock.clone())
                    .children(
                        self.wide_drop
                            .map(|(wide, _)| wide_drop_zone(wide.zone, cx)),
                    )
                    .children(floating)
                    .children(palette)
                    .children(notice),
            )
    }
}

/// Where a wide drop would put the pane, drawn over the dock as the dock
/// draws its own drop zone. `zone` is in window coordinates, so it is painted
/// rather than laid out.
fn wide_drop_zone(zone: Bounds<Pixels>, cx: &App) -> impl IntoElement + use<> {
    let color = cx.theme().tokens.drop_target;
    canvas(
        |_, _, _| {},
        move |_, _, window, _| window.paint_quad(fill(zone, color)),
    )
    .absolute()
    .size_full()
}
