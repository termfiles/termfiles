//! A combined tab: groups of its own, arranged as the window's are, shown,
//! switched and closed as one tab.
//!
//! To the dock it is in, it is one panel, a [`CombinedPanel`], which draws a
//! dock of its own. So whatever a window's groups can be, its groups can:
//! split any way, with several tabs each, one of them a combined tab again.
//! What is done to a group or a pane is done in the dock it is in, which
//! [`super::docks`] finds.
//!
//! It is no pane to the user, who sees those in it: every list of panes has
//! those in its place. One of them stands for it, its
//! [`front`](CombinedPanel::front): the tab has its title, and focus goes to
//! it as the tab is shown.

use gpui::prelude::*;
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Pixels, Render, Size,
    Window, div, px,
};
use gpui_kit::component::dock::{
    BasePanel, DockArea, NodeId, Panel as ComponentPanel, PanelEvent, PanelHandle,
};
use gpui_kit::component::{Icon, Sizable as _};

use crate::layout;

use super::super::panel::{Panel, WindowPanel};
use super::chrome::docked_title_suffix;

/// What it is called where it has no pane to name it.
const NAME: &str = "Combined tab";

pub struct CombinedPanel {
    /// Where its groups are.
    pub dock: Entity<DockArea>,
    /// The pane that stands for it: of those it shows, the one focused last.
    /// `None` while it shows none, every group in it being hidden or empty.
    /// The workspace keeps it (see `Workspace::refresh_combined`).
    pub front: Option<Panel>,
    /// The size it is laid out for, until it is first drawn: a save reads its
    /// groups' shares by it, and `Workspace::fit_combined` keeps it to the
    /// room there is.
    pub planned: (f32, f32),
    /// The window's size when that was so.
    pub planned_in: Size<Pixels>,
    /// Has focus while no pane stands for it.
    focus: FocusHandle,
    /// In a hidden group, and so not drawn.
    hidden: bool,
    /// The group whose lock it is under, if any, for its title bar. Kept by the
    /// workspace, as `front` is: finding it reads every combined tab, which
    /// cannot be done while this one is being drawn.
    pub locked: Option<NodeId>,
}

impl CombinedPanel {
    pub fn new(
        dock: Entity<DockArea>,
        planned: (f32, f32),
        planned_in: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            dock,
            front: None,
            planned,
            planned_in,
            focus: cx.focus_handle(),
            hidden: false,
            locked: None,
        }
    }
}

impl EventEmitter<PanelEvent> for CombinedPanel {}

impl Focusable for CombinedPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.front {
            Some(front) => front.focus(cx),
            None => self.focus.clone(),
        }
    }
}

impl BasePanel for CombinedPanel {
    fn panel_name(&self) -> &'static str {
        "combined"
    }

    /// Closed by its × alone, as a pane is (see `FilesPanel::closable`).
    fn closable(&self, _cx: &App) -> bool {
        false
    }

    /// A tab in a hidden group is not drawn, and its group gives up its
    /// place; see `Workspace::set_group_hidden`.
    fn visible(&self, _cx: &App) -> bool {
        !self.hidden
    }
}

impl ComponentPanel for CombinedPanel {
    fn title(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let front = { self.front.as_ref() }
            .and_then(|front| PanelHandle::of(&front.handle()).map(|front| front.title(window, cx)))
            .unwrap_or_else(|| NAME.into_any_element());
        div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .child(
                Icon::default()
                    .path("icons/layout-panel-left.svg")
                    .xsmall()
                    .flex_none(),
            )
            .child(div().min_w_0().truncate().child(front))
    }

    fn title_suffix(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let theme = &crate::settings::get(cx).theme;
        Some(docked_title_suffix(cx.entity_id(), self.locked, theme))
    }
}

impl Render for CombinedPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "combined-tab".to_string())
            .size_full()
            .when(self.front.is_none(), |root| root.track_focus(&self.focus))
            .child(self.dock.clone())
    }
}

impl WindowPanel for CombinedPanel {
    fn hidden(&self) -> bool {
        self.hidden
    }

    fn set_hidden(&mut self, hidden: bool) {
        self.hidden = hidden;
    }

    fn kind_label(&self, _cx: &App) -> String {
        NAME.to_string()
    }

    fn floating_title(&self, cx: &App) -> String {
        match &self.front {
            Some(front) => front.floating_title(cx),
            None => NAME.to_string(),
        }
    }

    /// Its groups are saved, by what saves the dock it is in.
    fn layout_pane(&self, _cx: &App) -> Option<layout::Pane> {
        None
    }
}
