//! The panels the window holds, docked or floating, as one type, and what
//! the window asks of every kind of them.
//!
//! The dock hands out a panel as an `AnyView`. [`Panel`] does the downcast
//! once, in [`Panel::of`], and the rest asks the panel itself; what a panel
//! answers is its kind's, by [`WindowPanel`], which each kind implements.
//!
//! A new kind of panel is a type that implements [`WindowPanel`] (and the
//! dock's `Panel`), a variant of [`Panel`], and an arm in `each_kind!` and
//! in [`Panel::of`]: everything the window asks then reaches it. Opening
//! one by a key or a layout is the further step of a [`PaneKind`] and a
//! `layout::Pane`, which the compiler leads through.
//!
//! A panel, not a pane: in this code a pane is what a panel shows
//! (`TerminalPane`, `FilesPane`; see `super`), though the UI says "pane" for
//! both.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{AnyView, App, Context, Entity, EntityId, FocusHandle, Focusable, Window};
use gpui_kit::component::dock::{BasePanelView, DockArea, panel_handle};

use crate::layout;

use super::dock::combined::CombinedPanel;
use super::dock::empty::EmptyPanel;
use super::file_log::pane::FileLogPanel;
use super::files::FilesPanel;
use super::link::{Link, Member};
use super::picker::chosen::ChosenPanel;
use super::places::PlacesPanel;
use super::preview::PreviewPanel;
use super::terminal::TerminalPanel;

/// The kinds of panel a user opens are the layout's kinds of pane, with
/// what each feeds and takes (see [`PaneKind`]).
pub use crate::layout::PaneKind;

/// What the window asks of a panel, whatever its kind.
pub trait WindowPanel: Focusable + Sized + 'static {
    /// In a hidden group, and so not drawn.
    fn hidden(&self) -> bool;

    /// Put it in a hidden group, or take it out; the dock asks before it
    /// draws the group.
    fn set_hidden(&mut self, hidden: bool);

    /// What it is, as a list of panes names it: "File pane", or a
    /// terminal's title.
    fn kind_label(&self, cx: &App) -> String;

    /// Its title bar's text while it floats.
    fn floating_title(&self, cx: &App) -> String;

    /// What a saved layout keeps of it; `None` for a panel a layout does
    /// not keep.
    fn layout_pane(&self, cx: &App) -> Option<layout::Pane>;

    /// The link it is in, if any.
    fn link(&self) -> Option<&Link> {
        None
    }

    /// It as a link member, for a kind that follows directories; `None`
    /// for one that does not.
    fn member(_this: &Entity<Self>) -> Option<Member> {
        None
    }
}

/// A panel in the window, docked or floating.
#[derive(Clone)]
pub enum Panel {
    Terminal(Entity<TerminalPanel>),
    Files(Entity<FilesPanel>),
    FileLog(Entity<FileLogPanel>),
    /// What a pick of many has added (see [`super::picker::chosen`]).
    Chosen(Entity<ChosenPanel>),
    /// What a file holds (see [`super::preview`]).
    Preview(Entity<PreviewPanel>),
    /// Folders to go to (see [`super::places`]).
    Places(Entity<PlacesPanel>),
    /// Groups of its own, as one tab: a panel to the dock, and to the user the
    /// panes in it (see [`super::dock::combined`]).
    Combined(Entity<CombinedPanel>),
    /// What a kept group holds while it has no tabs: a panel only to the
    /// dock (see [`super::dock::empty`]).
    Empty(Entity<EmptyPanel>),
}

/// Run `$body` on the entity of whichever kind `$panel` is, bound as
/// `$entity`: the one place, beside [`Panel::of`], that lists the kinds.
macro_rules! each_kind {
    ($panel:expr, $entity:ident => $body:expr) => {
        match $panel {
            Panel::Terminal($entity) => $body,
            Panel::Files($entity) => $body,
            Panel::FileLog($entity) => $body,
            Panel::Chosen($entity) => $body,
            Panel::Preview($entity) => $body,
            Panel::Places($entity) => $body,
            Panel::Combined($entity) => $body,
            Panel::Empty($entity) => $body,
        }
    };
}

impl Panel {
    /// The panel `view` is, if it is one of termfiles'.
    pub fn of(view: AnyView) -> Option<Self> {
        let view = match view.downcast::<TerminalPanel>() {
            Ok(terminal) => return Some(Self::Terminal(terminal)),
            Err(view) => view,
        };
        let view = match view.downcast::<FilesPanel>() {
            Ok(files) => return Some(Self::Files(files)),
            Err(view) => view,
        };
        let view = match view.downcast::<FileLogPanel>() {
            Ok(log) => return Some(Self::FileLog(log)),
            Err(view) => view,
        };
        let view = match view.downcast::<ChosenPanel>() {
            Ok(chosen) => return Some(Self::Chosen(chosen)),
            Err(view) => view,
        };
        let view = match view.downcast::<PreviewPanel>() {
            Ok(preview) => return Some(Self::Preview(preview)),
            Err(view) => view,
        };
        let view = match view.downcast::<PlacesPanel>() {
            Ok(places) => return Some(Self::Places(places)),
            Err(view) => view,
        };
        let view = match view.downcast::<CombinedPanel>() {
            Ok(combined) => return Some(Self::Combined(combined)),
            Err(view) => view,
        };
        view.downcast::<EmptyPanel>().ok().map(Self::Empty)
    }

    pub fn id(&self) -> EntityId {
        each_kind!(self, panel => panel.entity_id())
    }

    /// The kind of pane it is; `None` for a combined tab or a kept group's
    /// stand-in, which are none to the user.
    pub fn kind(&self) -> Option<PaneKind> {
        match self {
            Self::Terminal(_) => Some(PaneKind::Terminal),
            Self::Files(_) => Some(PaneKind::Files),
            Self::FileLog(_) => Some(PaneKind::FileLog),
            Self::Chosen(_) => Some(PaneKind::Chosen),
            Self::Preview(_) => Some(PaneKind::Preview),
            Self::Places(_) => Some(PaneKind::Places),
            Self::Combined(_) | Self::Empty(_) => None,
        }
    }

    /// The handle the dock keeps the panel by.
    pub fn handle(&self) -> Arc<dyn BasePanelView> {
        each_kind!(self, panel => panel_handle(panel.clone()))
    }

    /// Take the panel out of `dock`: a kept group's stand-in is the
    /// workspace's to take, not a removal's. Whether it was taken.
    pub fn remove_from(
        &self,
        dock: &mut DockArea,
        window: &mut Window,
        cx: &mut Context<DockArea>,
    ) -> bool {
        if self.is_empty() {
            return false;
        }
        each_kind!(self, panel => dock.remove_panel(panel.clone(), window, cx));
        true
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Self::Empty(_))
    }

    /// Whether it is a pane to the user.
    pub fn is_pane(&self) -> bool {
        self.kind().is_some()
    }

    /// The pane that stands for it: itself, or the one that does for a combined
    /// tab. `None` for a kept group's stand-in, or a combined tab that shows
    /// no pane.
    pub fn front(&self, cx: &App) -> Option<Panel> {
        match self {
            Self::Combined(combined) => combined.read(cx).front.clone(),
            Self::Empty(_) => None,
            pane => Some(pane.clone()),
        }
    }

    /// What gives the panel focus.
    pub fn focus(&self, cx: &App) -> FocusHandle {
        each_kind!(self, panel => panel.read(cx).focus_handle(cx))
    }

    /// Whether the panel is in a hidden group.
    pub fn hidden(&self, cx: &App) -> bool {
        each_kind!(self, panel => panel.read(cx).hidden())
    }

    /// Redraw the panel: its title bar, for example, which shows its group's lock.
    pub fn notify(&self, cx: &mut App) {
        each_kind!(self, panel => panel.update(cx, |_, cx| cx.notify()))
    }

    /// Mark the panel hidden or shown, which the dock asks it before drawing
    /// its group.
    pub fn set_hidden(&self, hidden: bool, cx: &mut App) {
        each_kind!(self, panel => panel.update(cx, |panel, cx| {
            panel.set_hidden(hidden);
            cx.notify();
        }))
    }

    /// The panel as a link member, for the kinds that follow directories.
    pub fn member(&self) -> Option<Member> {
        fn member_of<T: WindowPanel>(panel: &Entity<T>) -> Option<Member> {
            T::member(panel)
        }
        each_kind!(self, panel => member_of(panel))
    }

    /// The link the panel is in, if any.
    pub fn link(&self, cx: &App) -> Option<Link> {
        each_kind!(self, panel => panel.read(cx).link().cloned())
    }

    /// Where the panel is: see [`Member::dir`].
    pub fn dir(&self, cx: &App) -> Option<PathBuf> {
        self.member()?.dir(cx)
    }

    /// Where the panel is going: see [`Member::heading`].
    pub fn heading(&self, cx: &App) -> Option<PathBuf> {
        self.member()?.heading(cx)
    }

    /// Its title bar's text while it floats.
    pub fn floating_title(&self, cx: &App) -> String {
        each_kind!(self, panel => panel.read(cx).floating_title(cx))
    }

    /// What a saved layout keeps of the panel; `None` for one it does not.
    pub fn layout_pane(&self, cx: &App) -> Option<layout::Pane> {
        each_kind!(self, panel => panel.read(cx).layout_pane(cx))
    }

    /// The panel as a list of panes names it: its kind, and where it is.
    pub fn description(&self, cx: &App) -> String {
        let kind = each_kind!(self, panel => panel.read(cx).kind_label(cx));
        match self.dir(cx) {
            Some(dir) => format!("{kind} in {}", home_relative(&FilesPanel::shown(&dir, cx))),
            None => kind,
        }
    }
}

/// `dir`, with the home directory spelled `~`.
pub fn home_relative(dir: &Path) -> String {
    termfiles_files_ui::home_relative(dir)
}
