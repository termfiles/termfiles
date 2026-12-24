//! The window's contents: the dock, and what is drawn over it (the floating
//! panels, the palette, the notice, a wide drop); finding its panes, passing
//! their moves on, and running a row's steps.
//! What it does in parts of its own is in the modules beside this one:
//! [`super::building`] builds it from a layout, [`super::spawn`] builds
//! panels, [`super::opening`] opens them and [`super::closing`] closes
//! them, [`super::dock`] puts them in the dock and takes them out,
//! [`super::dragging`] follows the drags that move them,
//! [`super::dock::floating`] floats them, [`super::prompts`] asks through the
//! palette, and [`super::messages`] answers `termfiles msg`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{
    AnyView, App, Context, DragMoveEvent, Entity, EntityId, IntoElement, MouseUpEvent, Render,
    WeakEntity, Window, div, px, rgb,
};
use gpui_kit::base::TextSelectionLayer;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::dock::{AnyDrag, DockArea, DragPanel, NodeId, PanelId};

use crate::actions::context;
use crate::actions::picker::{
    Add as PickerAdd, Cancel as PickerCancel, Choose as PickerChoose,
    ClearAdded as PickerClearAdded, OpenChosen as PickerOpenChosen,
};
use crate::actions::workspace::Step;
use crate::layout;

use super::attach::Attachments;
use super::building::{Built, attachments_by_name, feeds_by_name, link_by_name};
use super::dock::chrome::dock_area;
use super::dock::docks::start_pane;
use super::dock::floating::{FloatingPanel, floating_panel};
use super::dock::groups::Groups;
use super::dock::shared::DockShared;
use super::dragging::{Drags, escape_lets_go, wide_drop_zone};
use super::editing::{Editing, over_edit_controls};
use super::feeds::{Feed, Feeds};
use super::file_ops::FileClipboard;
use super::files::{FilesMoved, FilesPanel};
use super::handlers::WorkspaceActions as _;
use super::hiding::Missed;
use super::leaving_archives::HeldArchives;
use super::modal::Modals;
use super::notice::Notice;
use super::pane_cards::Relation;
use super::panel::{PaneKind, Panel};
use super::picker::Picker;
use super::prompts::Prompt;
use super::saving::Saving;
use super::targets::PaneNames;
use super::terminal::{TerminalMoved, TerminalPanel};

/// The window's contents: a dock with the file pane and one or more terminals,
/// and any panels that have been popped out to float over it.
pub struct Workspace {
    /// The window's own dock. A combined tab in it has another; most code goes
    /// by all of them (see [`super::dock::docks`]).
    pub dock: Entity<DockArea>,
    /// The file pane the workspace was built with; new panels start in its
    /// directory. Weak, so closing it really drops it — new panels then start
    /// in the home directory.
    pub primary_files: WeakEntity<FilesPanel>,
    /// Panes lifted out of the dock, drawn over it. This list owns them.
    pub floating: Vec<FloatingPanel>,
    /// The command palette, while it is open.
    pub prompt: Option<Prompt>,
    pub saving: Saving,
    /// The message in the corner, while there is one.
    pub notice: Option<Notice>,
    /// What the workspace and the dock's renderer share: where the dock's
    /// nodes are drawn, the drops and the room for the bar it should leave,
    /// and the edit controls. See [`super::dock::shared`].
    pub dock_shared: DockShared,
    /// The drag under way, and the drop just made. See [`super::dragging`].
    pub drag: Drags,
    /// While the window's panes and groups are being edited, each group's
    /// controls drawn over it: the groups chosen there. See
    /// [`super::editing`].
    pub editing: Option<Editing>,
    /// Which pane closes with which. See [`super::attach`].
    pub attachments: Attachments,
    /// Which pane feeds what to which. See [`super::feeds`].
    pub feeds: Feeds,
    /// The pane whose feeds or attachments are shown over the panes, while
    /// they are. See [`super::pane_cards`].
    pub cards_shown: Option<(Relation, EntityId)>,
    /// The names a layout gave its panes, for a key to name one. See
    /// [`super::targets`].
    pub pane_names: PaneNames,
    /// What went wrong while the action of a `termfiles msg` ran, for its
    /// reply; `None` while no such action runs. See [`super::messages`].
    pub heard: Option<Vec<String>>,
    /// The files copied or cut, to paste. See [`super::file_ops`].
    pub clipboard: Option<FileClipboard>,
    /// The modal open, and those waiting for it. See [`super::modal`].
    pub modals: Modals,
    /// Archives no pane is in that are not unmounted yet. See
    /// [`super::leaving_archives`].
    pub held_archives: HeldArchives,
    /// The tab groups a layout named or keeps. See [`super::dock::groups`].
    pub groups: Groups,
    /// What is being chosen, when termfiles runs as a file chooser
    /// (`termfiles pick`). See [`super::picker`].
    pub picker: Option<Picker>,
    /// Esc cancelling a drag, leaving editing, or taking away the feeds
    /// shown, while the workspace lasts.
    /// See [`super::dragging`].
    pub _escape: gpui::Subscription,
    /// What came while the window was hidden, to do once it is shown. See
    /// [`super::hiding`].
    pub missed: Missed,
    /// Shown again and not drawn yet: see `Self::render`.
    pub just_shown: bool,
}

impl Workspace {
    /// A workspace arranged as `layout` says, `given` being the command
    /// line's paths its `"$args.N"` name (`termfiles_core::layout::check_args`
    /// has checked them).
    pub fn new(
        layout: &layout::Node,
        given: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let dock_shared = DockShared::default();
        let mut built = Built {
            given: given.to_vec(),
            dock_shared: dock_shared.clone(),
            ..Built::default()
        };
        let viewport = window.viewport_size();
        let extent = (f32::from(viewport.width), f32::from(viewport.height));
        let tree = Self::build(layout, extent, &mut built, window, cx);
        link_by_name(std::mem::take(&mut built.links), cx);

        let dock = dock_area("termfiles", &dock_shared, window, cx);
        dock.update(cx, |dock, cx| dock.set_center(tree, window, cx));

        let mut workspace = Self {
            prompt: None,
            saving: Saving::default(),
            notice: None,
            dock,
            primary_files: built
                .files
                .map(|files| files.downgrade())
                .unwrap_or_else(WeakEntity::new_invalid),
            floating: Vec::new(),
            dock_shared,
            drag: Drags::default(),
            editing: None,
            attachments: attachments_by_name(&built.names, &built.attached),
            feeds: feeds_by_name(&built.names, &built.feeds),
            cards_shown: None,
            pane_names: PaneNames::new(&built.names),
            heard: None,
            clipboard: None,
            modals: Modals::default(),
            held_archives: HeldArchives::default(),
            groups: Groups::default(),
            picker: None,
            _escape: escape_lets_go(window, cx),
            missed: Missed::default(),
            just_shown: false,
        };
        workspace.groups = Groups::numbered(&workspace.docks(cx), &built.groups, cx);
        workspace.refresh_combined(cx);
        workspace.start_focus(built.focus, window, cx);
        workspace.watch_dock(window, cx);
        // Groups the layout hides start hidden, focus going to a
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

    /// Give focus to the pane it starts on: the one shown by the group with
    /// `focus`, which `asked` is a tab of, or else the first terminal, or else
    /// the first file pane, in reading order, of those in view. One behind
    /// another tab is not drawn, and the window's keys would not reach it there.
    fn start_focus(
        &mut self,
        asked: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.shown_panes(&self.groups_in_view(cx), cx);
        let asked = { asked.and_then(|id| self.panel(id, cx)) }
            .and_then(|panel| panel.front(cx))
            .filter(|asked| shown.iter().any(|panel| panel.id() == asked.id()));
        let Some(focus) = asked.or_else(|| start_pane(&shown).cloned()) else {
            return;
        };
        focus.focus(cx).focus(window, cx);
        // Gaining focus is noted as a pane gains it later (see
        // `Self::watch_focus`), which it is not for this first one, set
        // before the window is drawn.
        if let Some(member) = focus.member() {
            self.note_focused(member.id(), cx);
        }
    }

    /// `pane` has focus now: it is the one focused last, for the feeds that go
    /// by that, a save, and the combined tabs it is in.
    pub fn note_focused(&mut self, pane: EntityId, cx: &mut Context<Self>) {
        self.feeds.focused(pane);
        self.refresh_combined(cx);
    }

    /// Subscribe to the dock's one event type: layout changes and host-owned
    /// drops. Split out so a test that assembles a workspace by hand wires the
    /// same path a real drag travels.
    pub fn watch_dock(&self, window: &mut Window, cx: &mut Context<Self>) {
        for dock in self.docks(cx) {
            cx.subscribe_in(&dock, window, Workspace::on_dock_event)
                .detach();
        }
    }

    /// Whether the palette or a dialog is open over the window: each takes
    /// its own Esc, ahead of what the window would do with it.
    pub fn is_asking(&self) -> bool {
        self.prompt.is_some() || self.modals.is_open()
    }

    /// Every pane in the window, docked (each tab of each group, in reading
    /// order) and then floating.
    pub fn all_panels(&self, cx: &App) -> Vec<Panel> {
        let floating = { self.floating.iter() }
            .filter_map(|floating| Panel::of(floating.handle.view()))
            .flat_map(|panel| self.panes_of(panel, cx));
        { self.panes_in(&self.dock, cx).into_iter() }
            .chain(floating)
            .collect()
    }

    /// `from` moved to `dir` itself, or gained focus there: the panes it
    /// feeds its directory follow, or show it, as it says (see
    /// [`super::feeds`]).
    pub fn feed_dir(&self, from: EntityId, dir: &Path, cx: &mut App) {
        for to in self.feeds.receivers(from, Feed::Dir) {
            match self.panel(to, cx) {
                Some(Panel::Preview(preview)) => {
                    preview.update(cx, |preview, cx| preview.show(dir.to_path_buf(), cx));
                }
                Some(panel) => {
                    if let Some(member) = panel.member() {
                        member.follow(dir, cx);
                    }
                }
                None => {}
            }
        }
    }

    /// A terminal's shell moved by itself: its link and the panes it feeds
    /// its directory follow.
    pub fn on_terminal_moved(
        &mut self,
        terminal: Entity<TerminalPanel>,
        TerminalMoved(dir): &TerminalMoved,
        cx: &mut Context<Self>,
    ) {
        if let Some(link) = terminal.read(cx).link.clone() {
            link.pass_on(terminal.entity_id(), dir, cx);
        }
        self.feed_dir(terminal.entity_id(), dir, cx);
        self.release_archives(cx);
    }

    /// A file pane moved by itself: its link and the panes it feeds its
    /// directory follow.
    pub fn on_files_moved(
        &mut self,
        files: Entity<FilesPanel>,
        FilesMoved(dir): &FilesMoved,
        cx: &mut Context<Self>,
    ) {
        if let Some(link) = files.read(cx).link.clone() {
            link.pass_on(files.entity_id(), dir, cx);
        }
        self.feed_dir(files.entity_id(), dir, cx);
        self.release_archives(cx);
    }

    /// The view of a panel, docked or floating.
    pub fn panel_view(&self, panel: EntityId, cx: &App) -> Option<AnyView> {
        let id = PanelId::from(panel);
        if let Some(dock) = self.dock_of_panel(id, cx) {
            return Some(dock.read(cx).panel(id)?.view());
        }
        self.floating
            .iter()
            .find(|floating| floating.id() == panel)
            .map(|floating| floating.handle.view())
    }

    /// A pane, docked or floating.
    pub fn panel(&self, panel: EntityId, cx: &App) -> Option<Panel> {
        self.panel_view(panel, cx).and_then(Panel::of)
    }

    /// A docked pane.
    pub fn docked_panel(&self, panel: PanelId, cx: &App) -> Option<Panel> {
        let dock = self.dock_of_panel(panel, cx)?;
        Panel::of(dock.read(cx).panel(panel)?.view())
    }

    /// Run `steps` in order, each from where focus is, as its key
    /// would, if its condition holds just before it runs.
    ///
    /// A step's action is dispatched for after this one is done, and the
    /// rest are run after that, so each condition is asked once the steps
    /// before it have acted. The window's context is gpui's last drawn one,
    /// which a step may have changed since; so its `Workspace` part is made
    /// anew, from the groups as they are now (see [`Self::key_context`]).
    pub fn run_steps(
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
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // gpui takes the window an entity is read in as it is drawn for the one
        // it is in. A pane that is not drawn, in a hidden group, is read here
        // once, or it would be in the window hidden before.
        if std::mem::take(&mut self.just_shown) {
            for panel in self.all_panels(cx) {
                panel.focus(cx);
            }
        }
        // Before the dock is drawn, which leaves room for the bar.
        self.make_room_for_bar(self.bar_shown(cx), cx);
        self.show_edit_controls(cx);
        let pane_cards = self.prepare_pane_cards(cx);
        // Built eagerly: the panels borrow `cx` while they are made.
        let floating: Vec<_> = self
            .floating
            .iter()
            .map(|floating| floating_panel(floating, pane_cards.get(&floating.id()), cx))
            .collect();
        let palette = self.render_palette(cx);
        let modal = self.render_modal();
        let notice = self.render_notice(cx);
        let edit_bar = self.render_edit_bar(cx);
        let bar = self.render_bar(cx);
        let cards_backdrop = self.render_cards_backdrop(cx);
        let picker = self.render_picker(window, cx);
        let picking = self.picker.is_some();
        // The window's background: the one layer under everything. The docked
        // groups are islands on it, and the bar is drawn straight on it, so
        // none of them paints a margin of its own.
        let backdrop = rgb(crate::settings::get(cx).theme.pane_gap);
        div()
            .key_context(self.key_context(cx))
            .size_full()
            .bg(backdrop)
            // All that is drawn in the window is in this font, but for what
            // sets its own: nothing else gives it gpui-kit's, whose root view
            // the window does without.
            .font_family(cx.theme().font_family.clone())
            .capture_any_mouse_up(cx.listener(|workspace, event: &MouseUpEvent, window, cx| {
                workspace.on_release(event.position, window, cx);
            }))
            .on_drag_move(cx.listener(
                |workspace, event: &DragMoveEvent<DragPanel>, _window, cx| {
                    workspace.on_tab_drag_move(event, cx);
                },
            ))
            .on_drag_move(
                cx.listener(|workspace, event: &DragMoveEvent<AnyDrag>, window, cx| {
                    workspace.on_any_drag_move(event, window, cx);
                }),
            )
            .workspace_actions(cx)
            // The dock over the bar; what is drawn over the window (the
            // palette, a modal) covers the bar too.
            .relative()
            .flex()
            .flex_col()
            // Its actions only while choosing, so the palette offers them
            // only then.
            .when(picking, |root| {
                root.on_action(cx.listener(|workspace, _: &PickerChoose, window, cx| {
                    workspace.choose(None, window, cx);
                }))
                .on_action(cx.listener(|workspace, _: &PickerCancel, _window, cx| {
                    workspace.cancel_picking(cx);
                }))
                .on_action(cx.listener(|workspace, _: &PickerAdd, window, cx| {
                    workspace.add_to_chosen(None, window, cx);
                }))
                .on_action(cx.listener(|workspace, _: &PickerClearAdded, _window, cx| {
                    workspace.clear_added(cx);
                }))
                .on_action(cx.listener(
                    |workspace, _: &PickerOpenChosen, window, cx| {
                        workspace.open_new(PaneKind::Chosen, None, window, cx);
                    },
                ))
            })
            // Where a press and a drag over a selectable text (a preview's)
            // become a selection: gpui-kit's TextView only takes double and
            // triple clicks by itself. The window's first child, as its docs
            // ask; it takes no room.
            .child(TextSelectionLayer)
            .children(picker)
            .child(
                div()
                    .debug_selector(|| "dock-area".to_string())
                    .relative()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    // The window's edge is as far from the cards as they are
                    // from each other (each keeps half of the spacing).
                    .p(px(crate::settings::get(cx).theme.card_gap()))
                    .child(self.dock.clone())
                    .children(
                        self.drag
                            .wide
                            .map(|(wide, _)| wide_drop_zone(wide.zone, cx)),
                    )
                    // Over the edit controls, as everything after them.
                    .children(floating.into_iter().map(over_edit_controls))
                    .children(edit_bar.map(over_edit_controls))
                    .children(notice.map(over_edit_controls)),
            )
            .children(bar)
            .children(cards_backdrop)
            .children(palette.map(over_edit_controls))
            .children(modal.map(over_edit_controls))
    }
}
