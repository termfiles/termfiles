//! A pane showing the file log (see [`super`]): what this
//! termfiles has done to files, newest first, kept up to date as more is
//! done. The pane itself is `termfiles-file-log-ui`'s; this makes it a dock
//! panel, shows it the log again as it changes, and takes its Undo and Redo
//! to the workspace (see [`super::super::undo`]).
//!
//! It is in no directory and follows none, so it takes no part in links or
//! feeds; it can be named, attached and closed with others, and floated,
//! like any pane. A layout opens one with `log = {}`, and Workspace: Open
//! File Log (`workspace::NewFileLog`) opens one.

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, Subscription,
    WeakEntity, Window, div,
};
use gpui_kit::component::dock::{BasePanel, Panel as ComponentPanel, PanelEvent};
use termfiles_file_log_ui::{FileLogPane, FileLogStyle, UndoAsked};

use crate::layout;

use super::super::dock::chrome::docked_title_suffix;
use super::super::panel::WindowPanel;
use super::super::workspace::Workspace;
use super::{FileLog, LogChanged};

pub struct FileLogPanel {
    pub pane: Entity<FileLogPane>,
    pub focus: FocusHandle,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// For its title bar to tell whether its group is immutable, and to
    /// take an entry's Undo to.
    pub workspace: WeakEntity<Workspace>,
    /// Takes an entry's Undo or Redo to the workspace.
    _undos: Subscription,
    /// Draws it again as the pane changes: it is drawn as part of this
    /// panel.
    _redraws: Subscription,
    /// Shows the pane the log again as it changes.
    _log: Subscription,
}

impl FileLogPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let state = FileLog::state(cx);
        let pane = cx.new(|_| FileLogPane::new(state));
        let log = cx.observe_global::<LogChanged>(|panel, cx| {
            let state = FileLog::state(cx);
            panel.pane.update(cx, |pane, cx| pane.show(state, cx));
        });
        let undos = cx.subscribe(&pane, |panel, _, UndoAsked(seq), cx| {
            let (workspace, seq) = (panel.workspace.clone(), *seq);
            // The workspace may read this panel while it undoes.
            cx.defer(move |cx| {
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| workspace.undo_logged(seq, cx));
                }
            });
        });
        let redraws = cx.observe(&pane, |_, _, cx| cx.notify());
        Self {
            pane,
            focus: cx.focus_handle(),
            hidden: false,
            workspace: WeakEntity::new_invalid(),
            _undos: undos,
            _redraws: redraws,
            _log: log,
        }
    }

    /// Whether the entry `seq` lists what it did.
    #[cfg(feature = "testing")]
    pub fn is_open(&self, seq: u64, cx: &App) -> bool {
        self.pane.read(cx).is_open(seq)
    }
}

impl EventEmitter<PanelEvent> for FileLogPanel {}

impl Focusable for FileLogPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for FileLogPanel {
    fn panel_name(&self) -> &'static str {
        "log"
    }

    /// A pane in a hidden group is not drawn, and its group gives up its
    /// place; see `Workspace::set_group_hidden`.
    fn visible(&self, _cx: &App) -> bool {
        !self.hidden
    }
}

impl ComponentPanel for FileLogPanel {
    fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child("file log")
    }

    fn title_suffix(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let locked = super::super::dock::chrome::locked_group(&self.workspace, cx.entity_id(), cx);
        Some(docked_title_suffix(
            cx.entity_id(),
            locked,
            &crate::settings::get(cx).theme,
        ))
    }
}

impl Render for FileLogPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &crate::settings::get(cx).theme;
        let style = FileLogStyle {
            background: theme.pane_background,
            text: theme.files_text,
            muted: theme.files_text_muted,
            error: theme.files_error,
            hover: theme.files_selection,
        };
        self.pane.update(cx, |pane, _| pane.set_style(style));
        div()
            .track_focus(&self.focus)
            .size_full()
            .child(self.pane.clone())
    }
}

impl WindowPanel for FileLogPanel {
    fn hidden(&self) -> bool {
        self.hidden
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    fn kind_label(&self, _cx: &App) -> String {
        "File log".to_string()
    }

    fn floating_title(&self, _cx: &App) -> String {
        "file log".to_string()
    }

    fn layout_pane(&self, _cx: &App) -> Option<layout::Pane> {
        Some(layout::Pane::FileLog)
    }
}
