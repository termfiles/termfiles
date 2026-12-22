//! What the cards over the panes ([`super::pane_cards`]) say of feeds
//! ([`super::feeds`]): which way each goes, what it carries, and whether
//! only the pane focused last gets it.

use gpui::EntityId;

use super::feeds::{Feed, Reach};
use super::pane_cards::{Lines, Ways};
use super::workspace::Workspace;

pub const WAYS: Ways = Ways {
    headings: ["Fed by the pane chosen", "Feeds the pane chosen"],
    unseen: ["Also feeds, not on screen", "Also fed by, not on screen"],
};

impl Workspace {
    /// The feeds from `chosen` to `other`, and those back. See
    /// [`Workspace::pane_cards`] for `seen`.
    pub fn feed_lines(&self, chosen: EntityId, other: EntityId, seen: bool) -> Lines {
        let receivers = if seen {
            ["this pane", "the pane chosen"]
        } else {
            ["it", "this pane"]
        };
        let lines = |from, to, receiver| {
            let feeds = self.feeds.between(from, to).into_iter();
            feeds.map(|feed| line(feed, receiver)).collect()
        };
        [
            lines(chosen, other, receivers[0]),
            lines(other, chosen, receivers[1]),
        ]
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
