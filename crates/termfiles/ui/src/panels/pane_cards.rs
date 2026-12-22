//! Showing how a pane goes with others over the panes themselves, since
//! nothing else on screen says so: what it feeds and what feeds it
//! (`workspace::ShowFeeds`, [`super::feed_map`]), or what closes with it and
//! what it closes with (`workspace::ShowAttachments`,
//! [`super::attachment_map`]).
//!
//! The pane chosen is outlined, and so is each pane that goes with it, with a
//! card over it saying how. A pane that is not on screen (behind another tab,
//! in a hidden group, or behind a zoomed one) has nowhere to put a card, so
//! the card of the pane chosen names it.
//!
//! It is there to be looked at: a click anywhere, or Esc, takes it away and
//! does nothing else. So does whatever opens over the window, and the pane
//! chosen going off the screen.
//!
//! What the cards say is worked out anew each time the workspace is drawn,
//! from what holds then. The dock's renderer draws those over docked panes,
//! as it does the edit controls (see [`super::editing`]).

use std::collections::HashMap;

use gpui::prelude::*;
use gpui::{App, Context, EntityId, IntoElement, SharedString, div, px, rgb, rgba};
use gpui_kit::component::dock::{NodeId, PanelId};

use crate::settings::Theme;

use super::dock::{active_panel_of, tab_groups};
use super::editing::CONTROLS_PRIORITY;
use super::panel::Panel;
use super::workspace::Workspace;

/// What about a pane is shown over the panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    Feeds,
    Attachments,
}

/// The two ways a pane can go with the pane chosen, and what is said of each:
/// first the way from the pane chosen (it feeds the other, or takes it along
/// as it closes), and then the way to it.
pub struct Ways {
    /// The headings of the card over the other pane.
    pub headings: [&'static str; 2],
    /// Those of the card over the pane chosen, for panes not on screen.
    pub unseen: [&'static str; 2],
}

/// The lines under each heading of [`Ways`] about one pane.
pub type Lines = [Vec<String>; 2];

/// What is drawn over one pane while the cards are shown.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneCard {
    pub pane: EntityId,
    /// Whether it is the pane chosen.
    pub chosen: bool,
    pub sections: Vec<Section>,
}

/// A heading of a card, and the lines under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub heading: SharedString,
    pub lines: Vec<SharedString>,
}

impl Section {
    fn new(heading: &'static str, lines: Vec<String>) -> Self {
        Self {
            heading: heading.into(),
            lines: lines.into_iter().map(Into::into).collect(),
        }
    }
}

impl Workspace {
    /// Show the `relation` of `pane` to others, or take that away if it is
    /// what is shown. With nothing to show, a notice says so.
    pub fn toggle_cards(&mut self, relation: Relation, pane: EntityId, cx: &mut Context<Self>) {
        if self.cards_shown == Some((relation, pane)) {
            self.hide_cards(cx);
            return;
        }
        let Some(name) = self.panel(pane, cx).map(|panel| panel.description(cx)) else {
            return;
        };
        let (any, none, what) = match relation {
            Relation::Feeds => (
                self.feeds.has_any(pane),
                "feeds no pane, and no pane feeds it",
                "feeds",
            ),
            Relation::Attachments => (
                self.attachments.has_any(pane),
                "is attached to no pane, and no pane is attached to it",
                "attachments",
            ),
        };
        if !any {
            let _ = self.show_notice(Ok(format!("{name} {none}")), cx);
            return;
        }
        if !self.on_screen(cx).contains(&pane) {
            let why = format!("{name} is not on screen, so its {what} cannot be shown");
            let _ = self.show_notice(Err(why), cx);
            return;
        }
        // Both are drawn over the groups.
        self.editing = None;
        self.cards_shown = Some((relation, pane));
        cx.notify();
    }

    /// Take the cards away, if any are shown. Whether any were.
    pub fn hide_cards(&mut self, cx: &mut Context<Self>) -> bool {
        let shown = self.cards_shown.take().is_some();
        if shown {
            cx.notify();
        }
        shown
    }

    /// The card over each pane concerned while cards are shown, for the
    /// workspace to draw over the floating ones; those over docked panes are
    /// handed to the dock's renderer. Done as the workspace is drawn, ahead
    /// of the dock, and where the cards stop being shown once something is
    /// open over the window, or the pane chosen has gone or is off the screen.
    pub fn prepare_pane_cards(&mut self, cx: &App) -> HashMap<EntityId, PaneCard> {
        let cards: HashMap<_, _> = self
            .pane_cards(cx)
            .into_iter()
            .map(|card| (card.pane, card))
            .collect();
        if cards.is_empty() {
            self.cards_shown = None;
        }
        let over_groups = self
            .shown_in_groups(cx)
            .into_iter()
            .filter_map(|(node, pane)| Some((node, cards.get(&pane)?.clone())))
            .collect();
        self.dock_shared.set_pane_cards(over_groups);
        cards
    }

    /// The cards shown, that of the pane chosen first; none while none are
    /// shown, or cannot be.
    pub fn pane_cards(&self, cx: &App) -> Vec<PaneCard> {
        let on_screen = self.on_screen(cx);
        let Some((relation, chosen)) = self
            .cards_shown
            .filter(|(_, pane)| on_screen.contains(pane) && !self.is_asking())
        else {
            return Vec::new();
        };
        let ways = match relation {
            Relation::Feeds => super::feed_map::WAYS,
            Relation::Attachments => super::attachment_map::WAYS,
        };
        let sections = |headings: [&'static str; 2], lines: Lines| {
            headings
                .into_iter()
                .zip(lines)
                .filter(|(_, lines)| !lines.is_empty())
                .map(|(heading, lines)| Section::new(heading, lines))
                .collect::<Vec<_>>()
        };
        let mut cards = Vec::new();
        let mut unseen = Lines::default();
        for other in self.all_panels(cx) {
            let pane = other.id();
            if pane == chosen {
                continue;
            }
            let seen = on_screen.contains(&pane);
            let lines = self.card_lines(relation, chosen, &other, seen, cx);
            if !seen {
                let name = other.description(cx);
                for (unseen, lines) in unseen.iter_mut().zip(lines) {
                    unseen.extend(lines.into_iter().map(|line| format!("{name}: {line}")));
                }
                continue;
            }
            let sections = sections(ways.headings, lines);
            if !sections.is_empty() {
                cards.push(PaneCard {
                    pane,
                    chosen: false,
                    sections,
                });
            }
        }
        let mut of_chosen = vec![Section::new("The pane chosen", Vec::new())];
        of_chosen.extend(sections(ways.unseen, unseen));
        cards.insert(
            0,
            PaneCard {
                pane: chosen,
                chosen: true,
                sections: of_chosen,
            },
        );
        cards
    }

    /// How `other` goes with the pane `chosen`, said on a card over `other`
    /// itself where it is `seen`, and else on the one over `chosen`.
    fn card_lines(
        &self,
        relation: Relation,
        chosen: EntityId,
        other: &Panel,
        seen: bool,
        cx: &App,
    ) -> Lines {
        match relation {
            Relation::Feeds => self.feed_lines(chosen, other.id(), seen),
            Relation::Attachments => self.attachment_lines(chosen, other.id(), seen, cx),
        }
    }

    /// Each group on screen, with the pane it shows: not one that is hidden,
    /// nor one behind a zoomed group.
    fn shown_in_groups(&self, cx: &App) -> Vec<(NodeId, EntityId)> {
        let dock = self.dock.read(cx);
        let zoomed = dock.zoomed_group();
        tab_groups(dock)
            .into_iter()
            .filter(|node| !self.groups.is_hidden(*node))
            .filter(|node| zoomed.is_none_or(|zoomed| zoomed == *node))
            .filter_map(|node| {
                let panel: PanelId = active_panel_of(dock, node)?;
                Some((node, self.docked_panel(panel, cx)?.id()))
            })
            .collect()
    }

    /// The panes on screen: the one each group shows, and those floating.
    fn on_screen(&self, cx: &App) -> Vec<EntityId> {
        self.shown_in_groups(cx)
            .into_iter()
            .map(|(_, pane)| pane)
            .chain(self.floating.iter().map(|floating| floating.id()))
            .collect()
    }

    /// While cards are shown, what covers the window and takes them away at
    /// a click, which reaches nothing under it.
    pub fn render_cards_backdrop(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        self.cards_shown?;
        let backdrop = div()
            .debug_selector(|| "cards-backdrop".to_string())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_any_mouse_down(cx.listener(|workspace, _, _window, cx| {
                cx.stop_propagation();
                workspace.hide_cards(cx);
            }));
        // Over the floating panes too, which are over the cards.
        Some(gpui::deferred(backdrop).with_priority(CONTROLS_PRIORITY + 2))
    }
}

/// `card` as it is drawn over its pane, filling it: the outline, and what it
/// says in the middle.
pub fn pane_card(card: &PaneCard, theme: &Theme) -> impl IntoElement + use<> {
    let (pane, accent) = (card.pane, theme.accent);
    let sections = card.sections.iter().map(|section| {
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_color(rgb(theme.accent))
                    .child(section.heading.clone()),
            )
            .children(section.lines.iter().cloned().map(|line| div().child(line)))
    });
    div()
        .debug_selector(move || format!("pane-card {pane}"))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .p(px(8.0))
        .rounded(px(theme.pane_radius))
        .border_2()
        .border_color(rgb(accent))
        // The pane chosen is told from the others by its tint.
        .when(card.chosen, |over| over.bg(rgba((accent << 8) | 0x40)))
        .child(
            div()
                .min_w_0()
                .max_w(px(320.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(theme.pane_border))
                .bg(rgb(theme.pane_background))
                .text_xs()
                .text_color(rgb(theme.text))
                .children(sections),
        )
}
