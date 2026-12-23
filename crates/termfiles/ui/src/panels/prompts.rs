//! What the workspace asks through the palette: the commands, a choice from
//! a list ([`Workspace::ask_pick`]), whether to go ahead
//! ([`Workspace::ask_confirm`]), and a line of text
//! ([`Workspace::ask_text`]). The palette itself is [`crate::palette`]; this
//! is what opens it, and hands back the answer.
//!
//! A question is asked with what to do once it is answered, so asking a new
//! one is a call to one of these and nothing else. That is always called,
//! once: with `None` when the question was closed, or another was asked in
//! its place. One asked while a modal is open waits for it to close (see
//! [`super::modal`]), which would be drawn over it.
//!
//! The panes to attach to or feed are asked here too, being of no one
//! module.

use gpui::prelude::*;
use gpui::{App, Context, EntityId, IntoElement, MouseButton, MouseDownEvent, Window, div, px};

use crate::palette::{Choices, Chosen, Palette, RowsFor};

use super::attach::When;
use super::feeds::{Feed, Reach};
use super::panel::Panel;
use super::workspace::Workspace;

/// The palette while it is open, with what to do with its answer.
pub struct Prompt {
    palette: Palette,
    then: Then,
}

type Then = Box<dyn FnOnce(&mut Workspace, Option<Chosen>, &mut Window, &mut Context<Workspace>)>;

/// What a pane is being chosen for (see [`Workspace::ask_panel_pick`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickFor {
    /// The panes linked with it ([`super::link`]).
    Link,
    /// The panes it closes with ([`super::attach`]).
    Attach,
    /// The panes it feeds this ([`super::feeds`]).
    Feed(Feed),
}

/// The ways one pane can be fed, as [`Workspace::ask_feed_reach`] lists them.
const REACHES: [Option<Reach>; 3] = [Some(Reach::All), Some(Reach::LastFocused), None];

/// The ways one pane can close with another, as [`Workspace::ask_attach_when`]
/// lists them.
const WHENS: [Option<When>; 3] = [Some(When::Any), Some(When::All), None];

impl Workspace {
    /// Offer the other panes for `pane` to link with, attach to, or feed (those
    /// that take what is fed), each marked with how it is already. Choosing
    /// one links it or takes it out of the link, and otherwise asks how it is
    /// to be.
    pub fn ask_panel_pick(
        &mut self,
        purpose: PickFor,
        panel: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A pane asked for what its kind has not (a key binding the action on
        // a preview, for example): nothing to choose.
        let kind = self.panel(panel, cx).and_then(|each| each.kind());
        let refused = kind.and_then(|kind| match purpose {
            PickFor::Link if !kind.follows() => {
                Some(format!("{} is in no directory to link", kind.named()))
            }
            PickFor::Feed(what) if !kind.feeds(what) => {
                Some(format!("{} has no `{}` to feed", kind.named(), what.key()))
            }
            _ => None,
        });
        if let Some(why) = refused {
            let _ = self.show_notice(Err(why), cx);
            return;
        }
        let link = |pane: &Panel| pane.member().and_then(|member| member.link_id(cx));
        let own_link = self.panel(panel, cx).as_ref().and_then(link);
        let mut rows = Vec::new();
        let mut choices = Vec::new();
        for each in self.all_panels(cx) {
            let other = each.id();
            if other == panel || !takes(purpose, &each) {
                continue;
            }
            let mut from = String::new();
            let state = match purpose {
                PickFor::Link => match link(&each) {
                    None => "  ",
                    in_link if in_link == own_link => "✓",
                    Some(other) => {
                        from = format!(" (in ⇄{other}, which it leaves)");
                        "  "
                    }
                },
                PickFor::Attach => match self.attachments.when(panel, other) {
                    Some(When::Any) => "✓",
                    Some(When::All) => "◐",
                    None => "  ",
                },
                PickFor::Feed(what) => match self.feeds.reach(panel, what, other) {
                    Some(Reach::All) => "✓",
                    Some(Reach::LastFocused) => "◐",
                    None => "  ",
                },
            };
            rows.push(other);
            choices.push(format!("{state} {}{from}", each.description(cx)));
        }
        let prompt = match purpose {
            PickFor::Link => "Link with which pane? (✓ linked: choosing it unlinks it)",
            PickFor::Attach => "Close with which pane? (✓ as it closes, ◐ once all of them have)",
            PickFor::Feed(Feed::Dir) => {
                "Feed the directory to which pane? (✓ always, ◐ when focused last)"
            }
            PickFor::Feed(Feed::Cursor) => {
                "Feed the entry under the cursor to which pane? (✓ always, ◐ when focused last)"
            }
        };
        self.ask_pick(prompt, choices, window, cx, move |this, row, window, cx| {
            let Some(&to) = row.and_then(|row| rows.get(row)) else {
                return;
            };
            match purpose {
                PickFor::Link => this.toggle_link(panel, to, cx),
                PickFor::Attach => this.ask_attach_when(panel, to, window, cx),
                PickFor::Feed(what) => this.ask_feed_reach(panel, what, to, window, cx),
            }
        });
    }

    /// Ask when `panel` is to close with `to`: as soon as that does, once it
    /// and the others chosen so all have, or not at all.
    fn ask_attach_when(
        &mut self,
        panel: EntityId,
        to: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.attachments.when(panel, to);
        let others: Vec<String> = { self.attachments.attached_to(panel, When::All) }
            .filter(|each| *each != to)
            .filter_map(|each| Some(self.panel(each, cx)?.description(cx)))
            .collect();
        let once_all = if others.is_empty() {
            "Once it and every pane split from it have closed".to_string()
        } else {
            format!("Once it and {} have all closed", others.join(", "))
        };
        let choices: Vec<String> = { WHENS.iter() }
            .map(|when| {
                let mark = if *when == now { "✓" } else { "  " };
                let label = match when {
                    Some(When::Any) => "As soon as it closes",
                    Some(When::All) => once_all.as_str(),
                    None => "Not at all",
                };
                format!("{mark} {label}")
            })
            .collect();
        let prompt = "Close with that pane when?";
        self.ask_pick(prompt, choices, window, cx, move |this, row, _, _| {
            if let Some(when) = row.and_then(|row| WHENS.get(row)) {
                this.attachments.set(panel, to, *when);
            }
        });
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
        let choices: Vec<String> = REACHES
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
        let prompt = "Feed that pane how?";
        self.ask_pick(prompt, choices, window, cx, move |this, row, _, _| {
            if let Some(reach) = row.and_then(|row| REACHES.get(row)) {
                this.feeds.set(panel, what, to, *reach);
            }
        });
    }

    /// Ask for one of `choices`, under `prompt`; `then` gets its place in
    /// them.
    pub fn ask_pick(
        &mut self,
        prompt: &'static str,
        choices: impl Into<Choices>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Option<usize>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let choices = choices.into();
        self.open_prompt(
            move |window, cx| Palette::pick(prompt, choices, window, cx),
            move |this, chosen, window, cx| {
                let row = match chosen {
                    Some(Chosen::Picked(row)) => Some(row),
                    _ => None,
                };
                then(this, row, window, cx)
            },
            window,
            cx,
        );
    }

    /// Ask whether to go ahead, doing `then` if so: `go_ahead` is the row
    /// that does, over one that cancels.
    pub fn ask_confirm(
        &mut self,
        prompt: &'static str,
        go_ahead: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let rows = vec![go_ahead, "Cancel".to_string()];
        self.ask_pick(prompt, rows, window, cx, move |this, row, window, cx| {
            if row == Some(0) {
                then(this, window, cx);
            }
        });
    }

    /// Ask for a line of text under `prompt`, `initial` to start from, the
    /// one row being `label` and what is typed.
    pub fn ask_text(
        &mut self,
        prompt: &'static str,
        label: &'static str,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Option<String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let rows = move |typed: &str| match typed {
            "" => Vec::new(),
            typed => vec![(format!("{label} “{typed}”"), typed.to_string())],
        };
        self.ask_text_among(prompt, initial, Box::new(rows), window, cx, then);
    }

    /// [`Self::ask_text`], offering the `rows` made from what is typed.
    pub fn ask_text_among(
        &mut self,
        prompt: &'static str,
        initial: &str,
        rows: RowsFor,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Option<String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let initial = initial.to_string();
        let this = cx.entity().downgrade();
        let redraw = move |cx: &mut App| {
            let _ = this.update(cx, |_, cx| cx.notify());
        };
        self.open_prompt(
            move |window, cx| Palette::ask_text(prompt, &initial, rows, redraw, window, cx),
            move |this, chosen, window, cx| {
                let text = match chosen {
                    Some(Chosen::Text(text)) => Some(text),
                    _ => None,
                };
                then(this, text, window, cx)
            },
            window,
            cx,
        );
    }

    /// Open the palette `make` makes, for `then` to have its answer, in
    /// place of the one open, if any; or once the modal open has closed.
    fn open_prompt(
        &mut self,
        make: impl FnOnce(&mut Window, &mut App) -> Palette + 'static,
        then: impl FnOnce(&mut Self, Option<Chosen>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modals.is_open() {
            return self.after_modal(move |this, window, cx| {
                this.open_prompt(make, then, window, cx);
            });
        }
        // Closed before the new one is made, which keeps what has focus to
        // give it back.
        self.leave_unanswered(window, cx);
        self.prompt = Some(Prompt {
            palette: make(window, cx),
            then: Box::new(then),
        });
        cx.notify();
    }

    /// Close the palette, if it is open, its question unanswered.
    fn leave_unanswered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Prompt { palette, then }) = self.prompt.take() {
            palette.restore_focus(window, cx);
            then(self, None, window, cx);
        }
    }

    /// The palette, while it is open.
    pub fn palette(&self) -> Option<&Palette> {
        self.prompt.as_ref().map(|prompt| &prompt.palette)
    }

    /// Open the command palette over whatever has focus; the same key
    /// again closes it.
    pub fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            self.close_palette(window, cx);
        } else if !self.modals.is_open() {
            self.open_prompt(Palette::open, |_, _, _, _| {}, window, cx);
        }
    }

    pub fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_unanswered(window, cx);
        self.after_asking(cx);
    }

    /// The palette or a modal is closed: what had to wait for it can go on.
    pub fn after_asking(&mut self, cx: &mut Context<Self>) {
        // A changed archive left while something else was asked is asked
        // about now.
        self.release_archives(cx);
        cx.notify();
    }

    /// Close the palette and act on `row` of it. No row there is as good as
    /// closed.
    pub fn run_palette(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Prompt { palette, then }) = self.prompt.take() else {
            return;
        };
        let chosen = palette.confirm(row, window, cx);
        then(self, chosen, window, cx);
        self.after_asking(cx);
    }

    /// The open palette, over everything else, and a backdrop whose click
    /// closes it.
    pub fn render_palette(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let palette = self.palette()?;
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
        let palette = palette.render(&crate::settings::get(cx).theme, confirm, cancel, cx);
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
/// link, one that follows; to be fed, one whose kind takes what is fed (see `PaneKind::takes`).
fn takes(purpose: PickFor, panel: &Panel) -> bool {
    match purpose {
        PickFor::Link => panel.kind().is_some_and(|kind| kind.follows()),
        PickFor::Attach => true,
        PickFor::Feed(what) => panel.kind().is_some_and(|kind| kind.takes(what)),
    }
}
