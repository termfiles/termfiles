//! Showing what a pane feeds, and what feeds it, over the panes themselves
//! (`workspace::ShowFeeds`), since nothing else on screen says so.
//!
//! The pane chosen is outlined, and so is each pane at the other end of one
//! of its feeds ([`super::feeds`]), with a card over it saying which way the
//! feed goes, what it carries, and whether only the pane focused last gets
//! it. A pane that is not on screen (behind another tab, in a hidden group,
//! or behind a zoomed one) has nowhere to put a card, so the card of the pane
//! chosen names it.
//!
//! It is there to be looked at: a click anywhere, or Esc, takes it away and
//! does nothing else. So does whatever opens over the window, and the pane
//! chosen going off the screen.
//!
//! What the cards say is worked out anew each time the workspace is drawn,
//! from the feeds as they are then. The dock's renderer draws those over
//! docked panes, as it does the edit controls (see [`super::editing`]).

use std::collections::HashMap;

use gpui::prelude::*;
use gpui::{App, Context, EntityId, IntoElement, SharedString, div, px, rgb, rgba};
use gpui_kit::component::dock::{NodeId, PanelId};

use crate::settings::Theme;

use super::dock::{active_panel_of, tab_groups};
use super::editing::CONTROLS_PRIORITY;
use super::feeds::{Feed, Reach};
use super::workspace::Workspace;

/// What is drawn over one pane while feeds are shown.
#[derive(Clone, Debug, PartialEq)]
pub struct FeedCard {
    pub pane: EntityId,
    /// Whether it is the pane whose feeds are shown.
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
    fn new(heading: &'static str, lines: Vec<SharedString>) -> Self {
        Self {
            heading: heading.into(),
            lines,
        }
    }
}

/// One feed as a line: what it carries, and when it reaches only the pane
/// focused last, that it does, that pane being called `receiver`.
fn line((what, reach): (Feed, Reach), receiver: &str) -> String {
    let what = match what {
        Feed::Dir => "The directory",
        Feed::Cursor => "The entry under the cursor",
    };
    match reach {
        Reach::All => what.to_string(),
        Reach::LastFocused => {
            format!("{what}, only when {receiver} is the one focused last")
        }
    }
}

impl Workspace {
    /// Show what `pane` feeds and what feeds it, or take that away if it is
    /// what is shown. With nothing to show, a notice says so.
    pub fn toggle_feeds_shown(&mut self, pane: EntityId, cx: &mut Context<Self>) {
        if self.feeds_shown == Some(pane) {
            self.hide_feeds(cx);
            return;
        }
        let Some(name) = self.panel(pane, cx).map(|panel| panel.description(cx)) else {
            return;
        };
        if !self.feeds.has_any(pane) {
            let _ = self.show_notice(
                Ok(format!("{name} feeds no pane, and no pane feeds it")),
                cx,
            );
            return;
        }
        if !self.on_screen(cx).contains(&pane) {
            let _ = self.show_notice(
                Err(format!(
                    "{name} is not on screen, so its feeds cannot be shown"
                )),
                cx,
            );
            return;
        }
        // Both are drawn over the groups.
        self.editing = None;
        self.feeds_shown = Some(pane);
        cx.notify();
    }

    /// Take the feeds shown away, if any are. Whether any were.
    pub fn hide_feeds(&mut self, cx: &mut Context<Self>) -> bool {
        let shown = self.feeds_shown.take().is_some();
        if shown {
            cx.notify();
        }
        shown
    }

    /// The card over each pane concerned while feeds are shown, for the
    /// workspace to draw over the floating ones; those over docked panes are
    /// handed to the dock's renderer. Done as the workspace is drawn, ahead
    /// of the dock, and where feeds stop being shown once something is open
    /// over the window, or the pane chosen has gone or is off the screen.
    pub fn prepare_feed_cards(&mut self, cx: &App) -> HashMap<EntityId, FeedCard> {
        let cards: HashMap<_, _> = self
            .feed_cards(cx)
            .into_iter()
            .map(|card| (card.pane, card))
            .collect();
        if cards.is_empty() {
            self.feeds_shown = None;
        }
        let over_groups = self
            .shown_in_groups(cx)
            .into_iter()
            .filter_map(|(node, pane)| Some((node, cards.get(&pane)?.clone())))
            .collect();
        self.dock_shared.set_feed_cards(over_groups);
        cards
    }

    /// The cards of the feeds shown, the pane chosen first; none while none
    /// are shown, or cannot be.
    pub fn feed_cards(&self, cx: &App) -> Vec<FeedCard> {
        let on_screen = self.on_screen(cx);
        let Some(chosen) = self
            .feeds_shown
            .filter(|pane| on_screen.contains(pane) && !self.is_asking())
        else {
            return Vec::new();
        };
        let mut cards = Vec::new();
        let (mut unseen_to, mut unseen_from) = (Vec::new(), Vec::new());
        for other in self.all_panels(cx) {
            let pane = other.id();
            let to = self.feeds.between(chosen, pane);
            let from = self.feeds.between(pane, chosen);
            if on_screen.contains(&pane) {
                let lines = |feeds: Vec<_>, receiver| {
                    feeds
                        .into_iter()
                        .map(|feed| line(feed, receiver).into())
                        .collect::<Vec<_>>()
                };
                let sections: Vec<_> = [
                    Section::new("Fed by the pane chosen", lines(to, "this pane")),
                    Section::new("Feeds the pane chosen", lines(from, "the pane chosen")),
                ]
                .into_iter()
                .filter(|section| !section.lines.is_empty())
                .collect();
                if !sections.is_empty() {
                    cards.push(FeedCard {
                        pane,
                        chosen: false,
                        sections,
                    });
                }
            } else {
                let name = other.description(cx);
                let lines = |feeds: Vec<_>, receiver| {
                    feeds
                        .into_iter()
                        .map(|feed| format!("{name}: {}", line(feed, receiver)).into())
                        .collect::<Vec<_>>()
                };
                unseen_to.extend(lines(to, "it"));
                unseen_from.extend(lines(from, "this pane"));
            }
        }
        let mut sections = vec![Section::new("The pane chosen", Vec::new())];
        if !unseen_to.is_empty() {
            sections.push(Section::new("Also feeds, not on screen", unseen_to));
        }
        if !unseen_from.is_empty() {
            sections.push(Section::new("Also fed by, not on screen", unseen_from));
        }
        cards.insert(
            0,
            FeedCard {
                pane: chosen,
                chosen: true,
                sections,
            },
        );
        cards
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

    /// While feeds are shown, what covers the window and takes them away at
    /// a click, which reaches nothing under it.
    pub fn render_feeds_backdrop(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        self.feeds_shown?;
        let backdrop = div()
            .debug_selector(|| "feeds-backdrop".to_string())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .on_any_mouse_down(cx.listener(|workspace, _, _window, cx| {
                cx.stop_propagation();
                workspace.hide_feeds(cx);
            }));
        // Over the floating panes too, which are over the cards.
        Some(gpui::deferred(backdrop).with_priority(CONTROLS_PRIORITY + 2))
    }
}

/// `card` as it is drawn over its pane, filling it: the outline, and what it
/// says in the middle.
pub fn feed_card(card: &FeedCard, theme: &Theme) -> impl IntoElement + use<> {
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
        .debug_selector(move || format!("feed-card {pane}"))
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
