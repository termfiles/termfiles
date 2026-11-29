//! The window's contents: the dock, and what is drawn over it (the floating
//! panels, the palette, the notice, a wide drop); building it from a layout,
//! opening, splitting and closing panels, and the drags that move them.
//! What it does in parts of its own is in the modules beside this one:
//! [`super::building`] builds it from a layout, [`super::spawn`] builds
//! panels, [`super::docking`] puts them in the dock and takes them out,
//! [`super::dragging`] follows the drags that move them,
//! [`super::floating`] floats them, [`super::prompts`] asks through the
//! palette, and [`super::messages`] answers `termfiles msg`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{
    AnyView, App, Context, DragMoveEvent, Entity, EntityId, IntoElement, MouseUpEvent, Render,
    WeakEntity, Window, div,
};
use gpui_kit::component::dock::{
    AnyDrag, DockArea, DockPlacement, DragPanel, NodeId, PaneRef, PanelId,
};

use termfiles_files::home_dir;

use crate::actions::context;
use crate::actions::workspace::{
    AttachTo, ChangeBarIcon, ClosePanel, FloatPanel, NewFileLog, NewFiles, NewFilesIn, NewFilesTab,
    NewTerminal, NewTerminalIn, NewTerminalTab, OpenCommandPalette, OpenLinkedFiles,
    OpenLinkedTerminal, RemoveFromBar, RunSteps, SaveLayout, SaveLayoutAs, SendMovesTo,
    ShowFileLog, SplitPane, Step, ToggleGroup, ToggleImmutable, ToggleImmutableGroup,
};
use crate::actions::workspace::{GroupTarget, PaneTarget};
use crate::layout;
use crate::palette::Palette;

use super::attach::Attachments;
use super::building::{Built, attachments_by_name, link_by_name, sends_by_name};
use super::chrome::dock_area;
use super::compress::CompressDialog;
use super::docking::{active_panel_of, insert_panel, remove_from_dock, tab_groups};
use super::dragging::{Dragged, wide_drop_zone};
use super::extract::AskingPassword;
use super::file_ops::FileClipboard;
use super::files::{FilesMoved, FilesPanel};
use super::floating::{FloatingDrag, FloatingPanel, floating_panel};
use super::groups::Groups;
use super::leaving_archives::HeldArchives;
use super::link::join;
use super::name_taken::Settling;
use super::notice::Notice;
use super::panel::{Panel, PanelKind};
use super::prompts::{Pick, PickFor};
use super::saving::Saving;
use super::sends::Sends;
use super::shares::{Shares, heir_of};
use super::targets::PaneNames;
use super::terminal::{TerminalMoved, TerminalPanel};
use super::wide_drop::{DropZones, WideDrop};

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
    /// The names a layout gave its panes, for a key to name one. See
    /// [`super::targets`].
    pub(super) pane_names: PaneNames,
    /// What went wrong while the action of a `termfiles msg` ran, for its
    /// reply; `None` while no such action runs. See [`super::messages`].
    pub(super) heard: Option<Vec<String>>,
    /// What the palette is choosing, while it is.
    pub(super) pick: Option<Pick>,
    /// The files copied or cut, to paste. See [`super::file_ops`].
    pub(super) clipboard: Option<FileClipboard>,
    /// The Compress modal, while it is open. See [`super::compress`].
    pub(super) compress_dialog: Option<Entity<CompressDialog>>,
    /// A taken name being asked about, while one is. See
    /// [`super::name_taken`].
    pub(super) settling: Option<Settling>,
    /// An archive's password being asked, while one is. See
    /// [`super::extract`].
    pub(super) asking_password: Option<AskingPassword>,
    /// A floating panel is being dragged, as far as the last move said:
    /// with Shift it docks, which an immutable group refuses.
    pub(super) dragging_floating: bool,
    /// Archives no pane is in that are not let go yet. See
    /// [`super::leaving_archives`].
    pub(super) held_archives: HeldArchives,
    /// The tab groups a layout named or keeps. See [`super::groups`].
    pub(super) groups: Groups,
    /// The docked panel being dragged by its tab, while one is.
    pub(super) dragging: Option<PanelId>,
    /// The tab whose drop is being made, until the drop is done: it is
    /// still in its old group while the dock moves it, which must not count
    /// as that group having a tab. See [`Self::tidy_kept`].
    pub(super) leaving: Option<PanelId>,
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

        // The keyboard starts on the tab the group with `focus` shows, or
        // else the first terminal, or else the first file pane, in reading
        // order, of the tabs the groups show: one behind another tab is not
        // drawn, and the window's keys would not reach it there.
        let shown = shown_tabs(dock.read(cx));
        let focus = built
            .focus
            .and_then(|focus| shown.iter().find(|panel| panel.id() == focus))
            .or_else(|| {
                shown
                    .iter()
                    .find(|panel| matches!(panel, Panel::Terminal(_)))
            })
            .or_else(|| shown.iter().find(|panel| matches!(panel, Panel::Files(_))))
            .cloned();
        if let Some(focus) = &focus {
            focus.focus(cx).focus(window, cx);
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
            pane_names: PaneNames::new(&built.names),
            heard: None,
            pick: None,
            clipboard: None,
            compress_dialog: None,
            settling: None,
            asking_password: None,
            dragging_floating: false,
            held_archives: HeldArchives::default(),
            groups,
            dragging: None,
            leaving: None,
        };
        // Gaining the keyboard is noted as a pane gains it later (see
        // `Self::watch_focus`), which it is not for this first one, set
        // before the window is drawn.
        if let Some(member) = focus.and_then(|panel| panel.member()) {
            workspace.sends.focused(member.id());
        }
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
        workspace.sync_immutable(cx);
        workspace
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
        // A tab beside another is a tab in its group.
        if beside.is_some_and(|beside| self.in_immutable(PanelId::from(beside), cx)) {
            self.refuse_immutable(cx);
            return;
        }
        let panel = Self::spawn(kind, self.new_panel_dir(cx), window, cx);
        let landing = beside.and_then(|beside| self.landing_at(beside, None, cx));
        self.dock.update(cx, |dock, cx| {
            insert_panel(dock, panel.handle(), landing, window, cx);
        });
    }

    /// A pane of `kind` as a tab beside the pane `target` names
    /// (`workspace::NewTerminalTab`, `workspace::NewFilesTab`). Beside the
    /// tab a group shows, it is a tab in that group, opened as
    /// `workspace::NewTerminalIn` opens one: a hidden group or an empty
    /// one it keeps takes it too.
    fn open_tab(
        &mut self,
        kind: PanelKind,
        target: &PaneTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let PaneTarget::ShownIn(group) = target {
            return self.open_in_group(group, kind, window, cx);
        }
        if let Some(beside) = self.pane_target(target, window, cx) {
            self.open_new(kind, Some(beside), window, cx);
        }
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(link) = terminal.read(cx).link.clone() {
            link.pass_on(terminal.entity_id(), dir, cx);
        }
        self.send_on(terminal.entity_id(), dir, cx);
        self.release_archives(window, cx);
    }

    /// A file pane moved by itself: its link and the panes it sends to follow.
    pub(super) fn on_files_moved(
        &mut self,
        files: &Entity<FilesPanel>,
        FilesMoved(dir): &FilesMoved,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(link) = files.read(cx).link.clone() {
            link.pass_on(files.entity_id(), dir, cx);
        }
        self.send_on(files.entity_id(), dir, cx);
        self.release_archives(window, cx);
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
        let dir = with.heading(cx).unwrap_or_else(|| self.new_panel_dir(cx));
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
        let dir = source.heading(cx).unwrap_or_else(|| self.new_panel_dir(cx));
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
            Panel::FileLog(_) => Panel::FileLog(Self::spawn_file_log(window, cx)),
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
        if self.in_immutable(PanelId::from(panel), cx) {
            self.refuse_immutable(cx);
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
        // A pane that closed may have been the last in an archive.
        self.release_archives(window, cx);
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
        let compress = self.render_compress_dialog();
        let name_taken = self.render_name_taken_dialog();
        let password = self.render_password_dialog();
        let notice = self.render_notice(cx);
        let bar = self.render_bar(cx);
        div()
            .key_context(self.key_context(cx))
            .size_full()
            .capture_any_mouse_up(cx.listener(|workspace, event: &MouseUpEvent, window, cx| {
                workspace.on_release(event.position, window, cx);
            }))
            .on_drag_move(cx.listener(
                |workspace, event: &DragMoveEvent<DragPanel>, _window, cx| {
                    let panel = event.drag(cx).panel();
                    // The bar shows itself while a tab is dragged, to be
                    // dropped on (see `super::bar`).
                    if workspace.dragging.is_none() {
                        cx.notify();
                    }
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
                        .map(|drag| drag.panel);
                    workspace.dragging_floating = panel.is_some();
                    let panel = panel.filter(|_| window.modifiers().shift);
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
            .on_action(
                cx.listener(|workspace, action: &ChangeBarIcon, window, cx| {
                    if let Some(node) = workspace.group_target(&action.0, window, cx) {
                        workspace.ask_bar_icon(node, window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|workspace, _: &ToggleImmutable, window, cx| {
                if let Some(node) = workspace.group_target(&GroupTarget::Focused, window, cx) {
                    workspace.toggle_immutable(node, cx);
                }
            }))
            .on_action(
                cx.listener(|workspace, action: &ToggleImmutableGroup, window, cx| {
                    if let Some(node) = workspace.group_target(&action.0, window, cx) {
                        workspace.toggle_immutable(node, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|workspace, action: &RemoveFromBar, window, cx| {
                    if let Some(node) = workspace.group_target(&action.0, window, cx) {
                        workspace.remove_from_bar(node, window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|workspace, _: &ShowFileLog, window, cx| {
                workspace.show_file_log(window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &NewFileLog, window, cx| {
                workspace.open_new(PanelKind::FileLog, None, window, cx);
            }))
            .on_action(cx.listener(|workspace, _: &NewFiles, window, cx| {
                workspace.open_new(PanelKind::Files, None, window, cx);
            }))
            .on_action(
                cx.listener(|workspace, action: &NewTerminalTab, window, cx| {
                    workspace.open_tab(PanelKind::Terminal, &action.0, window, cx);
                }),
            )
            .on_action(cx.listener(|workspace, action: &NewFilesTab, window, cx| {
                workspace.open_tab(PanelKind::Files, &action.0, window, cx);
            }))
            .on_action(cx.listener(|workspace, action: &ClosePanel, window, cx| {
                if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                    workspace.remove_panel(panel, window, cx);
                }
            }))
            .on_action(cx.listener(|workspace, action: &FloatPanel, window, cx| {
                if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                    workspace.float_panel(panel, window, cx);
                }
            }))
            .on_action(
                cx.listener(|workspace, action: &OpenLinkedFiles, window, cx| {
                    if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                        workspace.open_linked(PanelKind::Files, panel, window, cx);
                    }
                }),
            )
            .on_action(
                cx.listener(|workspace, action: &OpenLinkedTerminal, window, cx| {
                    if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                        workspace.open_linked(PanelKind::Terminal, panel, window, cx);
                    }
                }),
            )
            .on_action(cx.listener(|workspace, action: &AttachTo, window, cx| {
                if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                    workspace.ask_panel_pick(PickFor::Attach, panel, window, cx);
                }
            }))
            .on_action(cx.listener(|workspace, action: &SendMovesTo, window, cx| {
                if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                    workspace.ask_panel_pick(PickFor::Send, panel, window, cx);
                }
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
                if let Some(panel) = workspace.pane_target(&action.0, window, cx) {
                    workspace.split(panel, window, cx);
                }
            }))
            // The dock over the bar; what is drawn over the window (the
            // palette, a modal) covers the bar too.
            .relative()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .child(self.dock.clone())
                    .children(
                        self.wide_drop
                            .map(|(wide, _)| wide_drop_zone(wide.zone, cx)),
                    )
                    .children(floating)
                    .children(notice),
            )
            .children(bar)
            .children(palette)
            .children(compress)
            .children(name_taken)
            .children(password)
    }
}

/// The tab each group of `dock` shows, in reading order.
fn shown_tabs(dock: &DockArea) -> Vec<Panel> {
    let mut shown = Vec::new();
    if let Some(tree) = dock.layout(DockPlacement::Center) {
        tree.root().walk(&mut |node| {
            if let PaneRef::Tabs { panels, active_ix } = node.kind()
                && let Some(panel) = panels.get(active_ix)
                && let Some(panel) = dock.panel(*panel)
            {
                shown.extend(Panel::of(panel.view()));
            }
        });
    }
    shown
}
