//! Opening panes: one beside another or in a group of its own, a tab
//! beside the pane a key names, a pane linked with another, a places pane for
//! one, and a split.

use std::path::{Path, PathBuf};

use gpui::{App, Context, Entity, EntityId, Window, px};
use gpui_kit::component::dock::PanelId;

use termfiles_files_ui::home_dir;

use crate::actions::workspace::PaneTarget;

use super::attach::When;
use super::feeds::{Feed, Reach};
use super::files::FilesPanel;
use super::link::join;
use super::panel::{PaneKind, Panel};
use super::workspace::Workspace;

/// How wide a places pane opened beside a pane is, where there is room.
const PLACES_WIDTH: f32 = 200.0;

/// Where a pane split from another goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitTo {
    /// In a group of its own, right of the other's.
    Beside,
    /// In the other's group, as the tab after it.
    Tab,
}

impl Workspace {
    /// Show `path`, given to start at (`termfiles <path>`), once the panes
    /// have started in its `folder` (see [`crate::layout::Node::start_in`]):
    /// each file pane there puts its cursor on a file, or with `reveal`
    /// (`--reveal`) a folder, and the first takes focus. A layout
    /// with no file pane has one opened for it; one whose file panes all
    /// keep a `dir` of their own shows nothing of it.
    pub fn start_at(
        &mut self,
        path: &Path,
        folder: &Path,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let file_panes = |workspace: &Self, cx: &App| -> Vec<Entity<FilesPanel>> {
            workspace
                .all_panels(cx)
                .into_iter()
                .filter_map(|panel| match panel {
                    Panel::Files(files) => Some(files),
                    _ => None,
                })
                .collect()
        };
        if file_panes(self, cx).is_empty() {
            self.open_new(PaneKind::Files, None, window, cx);
        }
        let there: Vec<_> = file_panes(self, cx)
            .into_iter()
            .filter(|files| files.read(cx).cwd(cx) == folder)
            .collect();
        for files in &there {
            files.update(cx, |files, cx| files.show_path(path, reveal, window, cx));
        }
        if let Some(files) = there.into_iter().next() {
            self.focus_panel(&Panel::Files(files), window, cx);
        }
    }

    /// The directory new panels start in.
    pub fn new_panel_dir(&self, cx: &App) -> PathBuf {
        self.primary_files
            .upgrade()
            .map(|files| files.read(cx).cwd(cx))
            .or_else(home_dir)
            .unwrap_or_else(|| PathBuf::from("/"))
    }

    /// Open a pane of `kind`, as a tab in `beside`'s group, or in a group of
    /// its own when there is no `beside` or the dock no longer holds it (it
    /// was closed between the click and the action).
    pub fn open_new(
        &mut self,
        kind: PaneKind,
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
        self.insert_docked(panel.handle(), landing, window, cx);
    }

    /// A pane of `kind` as a tab beside the pane `target` names
    /// (`workspace::NewTerminalTab`, `workspace::NewFilesTab`). Beside the
    /// tab a group shows, it is a tab in that group, opened as
    /// `workspace::NewTerminalIn` opens one: a hidden group or an empty
    /// one it keeps takes it too.
    pub fn open_tab(
        &mut self,
        kind: PaneKind,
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

    /// Open a preview pane showing `path`, split off to the right of
    /// `beside` (the file pane it was asked from), as Files: Open in Preview
    /// (`files::OpenInPreview`) does. A new pane every time, so what another
    /// preview shows, or is fed, is left as it is.
    pub fn open_in_preview(
        &mut self,
        path: PathBuf,
        beside: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preview = Self::spawn_preview(window, cx);
        preview.update(cx, |preview, cx| preview.show(path, cx));
        self.open_beside(Panel::Preview(preview).handle(), beside, window, cx);
    }

    /// Open a pane of `kind` in `source`'s link group, in its directory,
    /// beside it.
    pub fn open_linked(
        &mut self,
        kind: PaneKind,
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

    /// Open a places pane at the left of the pane `source`, which goes to the
    /// folder clicked there, and give it focus. It closes once `source`, and any
    /// split from it, have closed. Where a places pane feeds `source` already,
    /// that one is brought on screen instead.
    pub fn open_places(&mut self, source: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.panel(source, cx).and_then(|panel| panel.kind()) else {
            return;
        };
        if !kind.follows() {
            let why = format!("{} goes to no folder clicked in Places", kind.named());
            let _ = self.show_notice(Err(why), cx);
            return;
        }
        let feeding = { self.all_panels(cx).into_iter() }
            .filter(|panel| matches!(panel, Panel::Places(_)))
            .find(|places| { self.feeds.reach(places.id(), Feed::Dir, source) }.is_some());
        if let Some(places) = feeding {
            self.reveal(&places, window, cx);
            return;
        }
        let places = Panel::Places(Self::spawn_places(window, cx));
        self.feeds
            .add(places.id(), Feed::Dir, vec![source], Reach::All);
        self.attachments.set(places.id(), source, Some(When::All));
        self.open_at_side(&places, source, px(PLACES_WIDTH), window, cx);
        self.reveal(&places, window, cx);
    }

    /// Whether `pane` can be split: see [`Feeds::can_split`](super::feeds::Feeds::can_split).
    pub fn can_split(&self, panel: EntityId) -> bool {
        self.feeds.can_split(panel)
    }

    /// Whether `pane` can be split into a tab next to it: it is in a group
    /// that takes one.
    pub fn can_split_in_tab(&self, panel: EntityId, cx: &App) -> bool {
        let group = self.group_of(PanelId::from(panel), cx);
        self.can_split(panel) && group.is_some_and(|node| !self.is_immutable(node, cx))
    }

    /// A new pane like `source`, in its directory: a terminal with the shell its
    /// layout named, a file pane showing its rows as it does. `None` for what is
    /// no pane.
    pub fn pane_like(
        &self,
        source: &Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Panel> {
        let dir = source.heading(cx).unwrap_or_else(|| self.new_panel_dir(cx));
        Some(match source {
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
            Panel::Chosen(_) => Panel::Chosen(Self::spawn_chosen(window, cx)),
            Panel::Preview(_) => Panel::Preview(Self::spawn_preview(window, cx)),
            Panel::Places(_) => Panel::Places(Self::spawn_places(window, cx)),
            Panel::Combined(_) | Panel::Empty(_) => return None,
        })
    }

    /// Open a pane like `pane`, in its directory, beside it or as a tab next
    /// to it, as `to` says, and have every feed reaching `pane` reach the new
    /// one too, the one of the two focused last, and the new one feed what
    /// `pane` does (see [`Feeds::split`](super::feeds::Feeds::split)). A pane
    /// that closes once `pane` and others have waits for the new one too. Nothing happens when it
    /// cannot be split.
    pub fn split(
        &mut self,
        panel: EntityId,
        to: SplitTo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_split(panel) {
            return;
        }
        let Some(source) = self.panel(panel, cx) else {
            return;
        };
        if to == SplitTo::Tab && !self.can_split_in_tab(panel, cx) {
            if self.in_immutable(PanelId::from(panel), cx) {
                self.refuse_immutable(cx);
            } else {
                let name = source.description(cx);
                let why = format!("{name} floats, so it has no group for another tab");
                let _ = self.show_notice(Err(why), cx);
            }
            return;
        }
        let Some(new) = self.pane_like(&source, window, cx) else {
            return;
        };
        self.feeds.split(panel, new.id());
        self.attachments.split(panel, new.id());
        match to {
            SplitTo::Beside => self.open_beside(new.handle(), panel, window, cx),
            SplitTo::Tab => self.open_next_to(&new, panel, window, cx),
        }
    }
}
