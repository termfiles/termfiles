//! What the cards over the panes ([`super::pane_cards`]) say of attachments
//! ([`super::attach`]): which panes close when the pane chosen does, and
//! which close it, through others too, since each close sets off the next.
//! One that waits for others to close too is given with those it waits for.
//! A pane in an immutable group stays, and what is attached to it with it,
//! so the cards say that.

use gpui::{App, EntityId};
use gpui_kit::component::dock::PanelId;

use super::attach::When;
use super::pane_cards::{Lines, Ways};
use super::workspace::Workspace;

pub const WAYS: Ways = Ways {
    headings: [
        "Closes with the pane chosen",
        "Closes the pane chosen with it",
    ],
    unseen: [
        "Also close with this pane, not on screen",
        "Also close this pane with them, not on screen",
    ],
};

impl Workspace {
    /// How `other` closes when `chosen` does, and `chosen` when `other`
    /// does. See [`Workspace::pane_cards`] for `seen`.
    pub fn attachment_lines(
        &self,
        chosen: EntityId,
        other: EntityId,
        seen: bool,
        cx: &App,
    ) -> Lines {
        let attached = if seen {
            [
                "Attached to the pane chosen",
                "The pane chosen is attached to this pane",
            ]
        } else {
            ["Attached to this pane", "This pane is attached to it"]
        };
        [
            self.closing_line(chosen, other, attached[0], cx),
            self.closing_line(other, chosen, attached[1], cx),
        ]
        .map(|line| line.into_iter().collect())
    }

    /// How `pane` closes when `closed` does; `None` if it does not.
    /// `attached` says that it is attached to it.
    fn closing_line(
        &self,
        closed: EntityId,
        pane: EntityId,
        attached: &str,
        cx: &App,
    ) -> Option<String> {
        let stays = |pane| self.in_immutable(PanelId::from(pane), cx);
        let names = |panes: Vec<EntityId>| {
            { panes.into_iter() }
                .filter_map(|pane| Some(self.panel(pane, cx)?.description(cx)))
                .collect::<Vec<_>>()
        };
        let Some(between) = self.attachments.way(closed, pane, stays) else {
            // Attached to it, and to others that stay open.
            self.attachments.when(pane, closed)?;
            let others = { self.attachments.attached_to(pane, When::All) }
                .filter(|other| *other != closed)
                .collect();
            return Some(format!(
                "{attached}, but only once these have closed too: {}",
                names(others).join(", ")
            ));
        };
        let how = if between.is_empty() {
            attached.to_string()
        } else {
            format!("Through {}", names(between).join(", then "))
        };
        Some(if stays(pane) {
            format!("{how}, but kept open while its group is immutable")
        } else {
            how
        })
    }
}
