//! What the workspace asks through the palette: the commands, a name to
//! save the layout under, and a choice from a list (the panes to attach to
//! or send to, an application to open a file with, a name for a file, and
//! whether to go ahead). The palette itself is [`crate::palette`]; this is
//! what opens it, and what is done with the row chosen.

use gpui::prelude::*;
use gpui::{App, Context, EntityId, IntoElement, MouseButton, MouseDownEvent, Window, div, px};

use crate::palette::{Chosen, Palette};
use crate::settings::Settings;

use super::file_ops::{ConfirmFor, NameFor};
use super::open_with::AppPick;
use super::workspace::Workspace;

/// What the palette is choosing, when it is asking to pick one of a list.
pub(super) enum Pick {
    /// Panes for a pane to attach to or send to.
    Panels(PanelPick),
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

/// What the palette is choosing for a pane: the pane, what for, and what
/// each row it lists stands for, in its order.
pub(super) struct PanelPick {
    purpose: PickFor,
    panel: EntityId,
    rows: Vec<PickRow>,
}

/// What a [`PanelPick`] is choosing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickFor {
    /// The panes it closes with ([`super::attach`]).
    Attach,
    /// The panes its moves are sent to ([`super::sends`]).
    Send,
}

/// One row of a [`PanelPick`].
#[derive(Clone, Copy, Debug)]
enum PickRow {
    Panel(EntityId),
    /// Whether its moves reach only the pane focused last.
    LastFocusedOnly,
}

impl Workspace {
    /// Offer the other panes for `pane` to attach to, or to send its moves
    /// to, each marked when it is already; choosing one adds or removes it.
    /// Sending has one more row first, choosing between all the panes it
    /// sends to and the one of them focused last.
    pub(super) fn ask_panel_pick(
        &mut self,
        purpose: PickFor,
        panel: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mark = |on: bool| if on { "✓" } else { "  " };
        let mut rows = Vec::new();
        let mut choices = Vec::new();
        if purpose == PickFor::Send {
            rows.push(PickRow::LastFocusedOnly);
            choices.push(format!(
                "{} Only to the one of them focused last",
                mark(self.sends.is_last_focused_only(panel))
            ));
        }
        for each in self.all_panels(cx) {
            let other = each.id();
            if other == panel {
                continue;
            }
            let on = match purpose {
                PickFor::Attach => self.attachments.is_attached(panel, other),
                PickFor::Send => self.sends.sends_to(panel, other),
            };
            rows.push(PickRow::Panel(other));
            choices.push(format!("{} {}", mark(on), each.description(cx)));
        }
        let prompt = match purpose {
            PickFor::Attach => "Close with which pane?",
            PickFor::Send => "Send moves to which pane?",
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
    pub(super) fn picked(&mut self, pick: PanelPick, ix: usize) {
        let panel = pick.panel;
        match (pick.purpose, pick.rows.get(ix)) {
            (PickFor::Attach, Some(PickRow::Panel(to))) => self.attachments.toggle(panel, *to),
            (PickFor::Send, Some(PickRow::Panel(to))) => self.sends.toggle(panel, *to),
            (_, Some(PickRow::LastFocusedOnly)) => {
                let only = self.sends.is_last_focused_only(panel);
                self.sends.set_last_focused_only(panel, !only);
            }
            (_, None) => {}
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

    /// Open the command palette over whatever has the keyboard; the same key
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
                Some(Pick::Panels(pick)) => self.picked(pick, ix),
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
