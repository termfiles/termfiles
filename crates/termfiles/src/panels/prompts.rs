//! What the workspace asks through the palette: the commands, a name to
//! save the layout under, and a choice from a list (the panes to attach to
//! or feed, and how, an application to open a file with, a name for a file, and
//! whether to go ahead). The palette itself is [`crate::palette`]; this is
//! what opens it, and what is done with the row chosen.

use gpui::prelude::*;
use gpui::{App, Context, EntityId, IntoElement, MouseButton, MouseDownEvent, Window, div, px};

use crate::palette::{Chosen, Palette};
use crate::settings::Settings;

use super::feeds::{Feed, Reach};
use super::file_ops::{ConfirmFor, NameFor};
use super::open_with::AppPick;
use super::panel::Panel;
use super::workspace::Workspace;

/// What the palette is choosing, when it is asking to pick one of a list.
pub(super) enum Pick {
    /// Panes for a pane to attach to or feed.
    Panels(PanelPick),
    /// How a pane feeds one other, once that pane is picked: always, only
    /// when it is the one focused last, or not at all, in that order.
    FeedReach {
        panel: EntityId,
        what: Feed,
        to: EntityId,
    },
    /// The application to open a file with. See [`super::open_with`].
    App(AppPick),
    /// A name for a file. See [`super::file_ops`].
    Name(NameFor),
    /// Whether to go ahead. See [`super::file_ops`].
    Confirm(ConfirmFor),
    /// An entry of the file log, as listed. See [`super::file_log`].
    FileLog(Vec<super::file_log::Entry>),
    /// What an entry of the file log did, item by item: nothing to choose.
    FileLogDetails,
    /// A new icon for a group's button in the bar: the icons, as listed.
    /// See [`super::bar`].
    BarIcon {
        node: gpui_kit::component::dock::NodeId,
        icons: Vec<String>,
    },
    /// A name for a group. See [`super::editing`].
    GroupName(gpui_kit::component::dock::NodeId),
    /// Whether to close every pane in the groups chosen. See
    /// [`super::selection`].
    CloseGroups(Vec<gpui_kit::component::dock::NodeId>),
}

/// What the palette is choosing for a pane: the pane, what for, and the
/// panes it lists, in its order.
pub(super) struct PanelPick {
    purpose: PickFor,
    panel: EntityId,
    rows: Vec<EntityId>,
}

/// What a [`PanelPick`] is choosing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickFor {
    /// The panes it closes with ([`super::attach`]).
    Attach,
    /// The panes it feeds this ([`super::feeds`]).
    Feed(Feed),
}

/// The ways one pane can be fed, as [`Pick::FeedReach`] lists them.
const REACHES: [Option<Reach>; 3] = [Some(Reach::All), Some(Reach::LastFocused), None];

impl Workspace {
    /// Offer the other panes for `pane` to attach to, or to feed: for
    /// attaching, each marked when it is already, and choosing one adds or
    /// removes it; for feeding, the panes that take what is fed, each with
    /// how it is fed, and choosing one asks how it is to be.
    pub(super) fn ask_panel_pick(
        &mut self,
        purpose: PickFor,
        panel: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A pane asked to feed what its kind has not (a key binding the
        // action on a preview, for example): nothing to choose.
        if let PickFor::Feed(what) = purpose {
            let kind = self.panel(panel, cx).and_then(|each| each.kind());
            if let Some(kind) = kind.filter(|kind| !kind.feeds(what)) {
                let _ = self.show_notice(
                    Err(format!("{} has no `{}` to feed", kind.named(), what.key())),
                    cx,
                );
                return;
            }
        }
        let mut rows = Vec::new();
        let mut choices = Vec::new();
        for each in self.all_panels(cx) {
            let other = each.id();
            if other == panel || !takes(purpose, &each) {
                continue;
            }
            let state = match purpose {
                PickFor::Attach => {
                    if self.attachments.is_attached(panel, other) {
                        "✓"
                    } else {
                        "  "
                    }
                }
                PickFor::Feed(what) => match self.feeds.reach(panel, what, other) {
                    Some(Reach::All) => "✓",
                    Some(Reach::LastFocused) => "◐",
                    None => "  ",
                },
            };
            rows.push(other);
            choices.push(format!("{state} {}", each.description(cx)));
        }
        let prompt = match purpose {
            PickFor::Attach => "Close with which pane?",
            PickFor::Feed(Feed::Dir) => {
                "Feed the directory to which pane? (✓ always, ◐ when focused last)"
            }
            PickFor::Feed(Feed::Cursor) => {
                "Feed the entry under the cursor to which pane? (✓ always, ◐ when focused last)"
            }
        };
        self.open_palette(
            Palette::pick(prompt, choices, window, cx),
            Some(Pick::Panels(PanelPick {
                purpose,
                panel,
                rows,
            })),
            cx,
        );
    }

    /// Act on a row of [`Self::ask_panel_pick`]'s.
    pub(super) fn picked(
        &mut self,
        pick: PanelPick,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(&to) = pick.rows.get(ix) else {
            return;
        };
        match pick.purpose {
            PickFor::Attach => self.attachments.toggle(pick.panel, to),
            PickFor::Feed(what) => self.ask_feed_reach(pick.panel, what, to, window, cx),
        }
    }

    /// Ask how `panel` is to feed `what` to `to`: always, only when `to` is
    /// the one focused last of those it feeds that way, or not at all.
    fn ask_feed_reach(
        &mut self,
        panel: EntityId,
        what: Feed,
        to: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.feeds.reach(panel, what, to);
        // The others fed only when focused last, by name, so the choice
        // says which it is among.
        let among: Vec<String> = self
            .feeds
            .of(panel)
            .filter(|feed| feed.what == what && feed.reach == Reach::LastFocused)
            .flat_map(|feed| feed.to.clone())
            .filter(|each| *each != to)
            .filter_map(|each| Some(self.panel(each, cx)?.description(cx)))
            .collect();
        let last_focused = if among.is_empty() {
            "Only when it is the one focused last".to_string()
        } else {
            format!(
                "Only when it is the one focused last, of it and {}",
                among.join(", ")
            )
        };
        let choices = REACHES
            .iter()
            .map(|reach| {
                let mark = if *reach == now { "✓" } else { "  " };
                let label = match reach {
                    Some(Reach::All) => "Always",
                    Some(Reach::LastFocused) => last_focused.as_str(),
                    None => "Not at all",
                };
                format!("{mark} {label}")
            })
            .collect();
        self.open_palette(
            Palette::pick("Feed that pane how?", choices, window, cx),
            Some(Pick::FeedReach { panel, what, to }),
            cx,
        );
    }

    /// Act on a row of [`Self::ask_feed_reach`]'s.
    pub(super) fn feed_reach_picked(
        &mut self,
        panel: EntityId,
        what: Feed,
        to: EntityId,
        ix: usize,
    ) {
        if let Some(reach) = REACHES.get(ix) {
            self.feeds.set(panel, what, to, *reach);
        }
    }

    /// Open `palette` over the window, `pick` saying what its rows or the
    /// text typed are for, when it asks for one (see [`Self::run_palette`]).
    pub(super) fn open_palette(
        &mut self,
        palette: Palette,
        pick: Option<Pick>,
        cx: &mut Context<Self>,
    ) {
        self.palette = Some(palette);
        self.pick = pick;
        cx.notify();
    }

    /// Open the command palette over whatever has focus; the same key
    /// again closes it.
    pub(super) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
        } else {
            self.open_palette(Palette::open(window, cx), None, cx);
        }
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Closing the question about a changed archive keeps it open.
        if let Some(Pick::Confirm(ConfirmFor::WriteBack { mount })) = self.pick.take() {
            self.write_back_chosen(mount, usize::MAX, cx);
        }
        if let Some(palette) = self.palette.take() {
            palette.restore_focus(window, cx);
        }
        self.after_palette(window, cx);
    }

    /// The palette is closed: what had to wait for it can go on.
    fn after_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A changed archive left while the palette was open for something
        // else is asked about now.
        self.release_archives(window, cx);
        cx.notify();
    }

    pub(super) fn run_palette(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let pick = self.pick.take();
        let Some(palette) = self.palette.take() else {
            return;
        };
        match palette.confirm(row, window, cx) {
            Some(Chosen::LayoutName(name)) => {
                let _ = self.save_layout_as(&name, cx);
            }
            Some(Chosen::Picked(ix)) => match pick {
                Some(Pick::Panels(pick)) => self.picked(pick, ix, window, cx),
                Some(Pick::FeedReach { panel, what, to }) => {
                    self.feed_reach_picked(panel, what, to, ix)
                }
                Some(Pick::App(pick)) => self.open_with_picked(pick, ix, window, cx),
                Some(Pick::Confirm(what)) => self.confirmed(what, ix, window, cx),
                Some(Pick::FileLog(entries)) => self.file_log_picked(entries, ix, window, cx),
                Some(Pick::BarIcon { node, icons }) => self.bar_icon_picked(node, &icons, ix, cx),
                Some(Pick::CloseGroups(nodes)) => self.close_groups_answered(nodes, ix, window, cx),
                Some(Pick::Name(_) | Pick::FileLogDetails | Pick::GroupName(_)) => {}
                None => {}
            },
            Some(Chosen::Text(text)) => match pick {
                Some(Pick::Name(what)) => self.named(what, text, window, cx),
                Some(Pick::GroupName(node)) => self.group_named(node, text, cx),
                _ => {}
            },
            Some(Chosen::Ran) => {}
            // No row there: as good as closed, which a question about a
            // changed archive still hears.
            None => {
                if let Some(Pick::Confirm(what)) = pick {
                    self.confirmed(what, usize::MAX, window, cx);
                }
            }
        }
        self.after_palette(window, cx);
    }

    /// The open palette, over everything else, and a backdrop whose click
    /// closes it.
    pub(super) fn render_palette(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let palette = self.palette.as_ref()?;
        let this = cx.entity().downgrade();
        let confirm = {
            let this = this.clone();
            move |row, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |workspace, cx| workspace.run_palette(row, window, cx));
            }
        };
        let cancel = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |workspace, cx| workspace.close_palette(window, cx));
        };
        let palette = palette.render(&Settings::get(cx).theme, confirm, cancel, cx);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(64.0))
                // Over the panes: nothing behind it is hovered, clicked or
                // scrolled while the palette is open, a wheel over it included.
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|workspace, _: &MouseDownEvent, window, cx| {
                        workspace.close_palette(window, cx);
                    }),
                )
                // A click inside the palette is the palette's, not the
                // backdrop's.
                .child(
                    div()
                        .debug_selector(|| "palette".to_string())
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(palette),
                ),
        )
    }
}

/// Whether `panel` can be picked for `purpose`: any pane to close with; to
/// be fed, one whose kind takes what is fed (see `PaneKind::takes`).
fn takes(purpose: PickFor, panel: &Panel) -> bool {
    match purpose {
        PickFor::Attach => true,
        PickFor::Feed(what) => panel.kind().is_some_and(|kind| kind.takes(what)),
    }
}
