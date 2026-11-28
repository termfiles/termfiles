//! Sending a pane's moves to others, one way: the panes it sends to follow
//! it, and it does not follow them.
//!
//! A send has a direction, set pane by pane, and each sending pane says
//! which of the panes it sends to a move reaches: all of them, or only the
//! one that had the keyboard last. So two file panes in different
//! directories can both send to one terminal, which goes to whichever was
//! focused last, while the terminal sends only to the one focused last of
//! the two, and the other stays where it is.
//!
//! A pane sends its directory both when it moves by itself and when it
//! gains the keyboard, so focusing a pane brings the panes it sends to round
//! to it (a terminal still waiting to move as asked sends where it is going,
//! not where its shell still is). A pane that moved because something was
//! sent to it does not send that on, as with links (see [`super::link`]):
//! nothing bounces back, even between two panes that send to each other.
//!
//! Sends sit beside links rather than replacing them: a link is the common
//! case of every pane following every other, and a send the exception that
//! needs a direction.

use gpui::EntityId;

/// Which pane sends to which, how, and which pane had the keyboard when.
#[derive(Debug, Default)]
pub(super) struct Sends {
    /// `(from, to)`: `to` follows `from`'s moves.
    edges: Vec<(EntityId, EntityId)>,
    /// The panes whose moves reach only the one they send to that was
    /// focused last.
    last_focused_only: Vec<EntityId>,
    /// Every pane that has had the keyboard, the most recent last.
    focused: Vec<EntityId>,
}

impl Sends {
    pub(super) fn sends_to(&self, from: EntityId, to: EntityId) -> bool {
        self.edges.contains(&(from, to))
    }

    /// Make `from` send to `to`. A pane does not send to itself.
    pub(super) fn add(&mut self, from: EntityId, to: EntityId) {
        if from != to && !self.sends_to(from, to) {
            self.edges.push((from, to));
        }
    }

    /// Make `from` send to `to`, or stop it if it did.
    pub(super) fn toggle(&mut self, from: EntityId, to: EntityId) {
        if self.sends_to(from, to) {
            self.edges.retain(|edge| *edge != (from, to));
        } else {
            self.add(from, to);
        }
    }

    /// The panes `from` sends to, in the order they were added.
    pub(super) fn targets(&self, from: EntityId) -> impl Iterator<Item = EntityId> + '_ {
        self.edges
            .iter()
            .filter(move |(each, _)| *each == from)
            .map(|(_, to)| *to)
    }

    /// The panes that send to `to`.
    pub(super) fn senders(&self, to: EntityId) -> impl Iterator<Item = EntityId> + '_ {
        self.edges
            .iter()
            .filter(move |(_, each)| *each == to)
            .map(|(from, _)| *from)
    }

    /// Whether `pane` can be split (see `Workspace::split`): every pane that
    /// sends to it either sends to the last focused only already, or sends
    /// to it alone, so turning it to the last focused changes nothing it
    /// meant. A pane sending to two or more at once wants them all to
    /// follow, which a split would undo.
    pub(super) fn can_split(&self, panel: EntityId) -> bool {
        self.senders(panel)
            .all(|from| self.is_last_focused_only(from) || self.targets(from).count() < 2)
    }

    /// `pane` was split into `new`, which takes its place in the sends both
    /// ways: whatever sends to `pane` sends to `new` too, only to the one of
    /// the two focused last, and `new` sends where `pane` does, the same way.
    pub(super) fn split(&mut self, panel: EntityId, new: EntityId) {
        let senders: Vec<EntityId> = self.senders(panel).collect();
        for from in senders {
            self.add(from, new);
            self.set_last_focused_only(from, true);
        }
        let targets: Vec<EntityId> = self.targets(panel).collect();
        for to in targets {
            self.add(new, to);
        }
        let only = self.is_last_focused_only(panel);
        self.set_last_focused_only(new, only);
    }

    pub(super) fn is_last_focused_only(&self, from: EntityId) -> bool {
        self.last_focused_only.contains(&from)
    }

    pub(super) fn set_last_focused_only(&mut self, from: EntityId, only: bool) {
        self.last_focused_only.retain(|each| *each != from);
        if only {
            self.last_focused_only.push(from);
        }
    }

    /// Of the panes `among` allows, the one that had the keyboard most
    /// recently, if any has.
    pub(super) fn most_recent(&self, among: impl Fn(EntityId) -> bool) -> Option<EntityId> {
        self.focused
            .iter()
            .rev()
            .copied()
            .find(|panel| among(*panel))
    }

    /// `pane` has just gained the keyboard.
    pub(super) fn focused(&mut self, panel: EntityId) {
        self.focused.retain(|each| *each != panel);
        self.focused.push(panel);
    }

    /// The panes a move of `from`'s reaches: every one it sends to, or for a
    /// pane that sends to the last focused only, the one of them focused
    /// most recently — the first it sends to, while none has been.
    pub(super) fn receivers(&self, from: EntityId) -> Vec<EntityId> {
        let targets: Vec<EntityId> = self.targets(from).collect();
        if !self.is_last_focused_only(from) {
            return targets;
        }
        let latest = self
            .focused
            .iter()
            .rev()
            .find(|panel| targets.contains(panel))
            .or(targets.first());
        latest.into_iter().copied().collect()
    }

    /// `closed` has closed: forget everything about it.
    pub(super) fn closed(&mut self, closed: EntityId) {
        self.edges
            .retain(|(from, to)| *from != closed && *to != closed);
        self.last_focused_only.retain(|each| *each != closed);
        self.focused.retain(|each| *each != closed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> EntityId {
        EntityId::from(n)
    }

    #[test]
    fn a_move_reaches_every_target_or_the_last_focused() {
        let (term, a, b) = (id(1), id(2), id(3));
        let mut sends = Sends::default();
        sends.add(term, a);
        sends.add(term, b);
        sends.add(term, term);
        assert_eq!(sends.receivers(term), [a, b], "all, and not itself");
        assert_eq!(sends.receivers(a), [], "one way");

        sends.set_last_focused_only(term, true);
        assert_eq!(sends.receivers(term), [a], "none focused yet: the first");
        sends.focused(b);
        sends.focused(term);
        assert_eq!(
            sends.receivers(term),
            [b],
            "b had the keyboard last of the two"
        );
        sends.focused(a);
        assert_eq!(sends.receivers(term), [a]);
    }

    #[test]
    fn a_split_takes_the_panes_place_both_ways() {
        let (term, a, b, other) = (id(1), id(2), id(3), id(4));
        let mut sends = Sends::default();
        sends.add(term, a);
        sends.add(a, term);
        assert!(sends.can_split(a), "term sends to a alone");
        sends.split(a, b);
        assert_eq!(sends.targets(term).collect::<Vec<_>>(), [a, b]);
        assert!(sends.is_last_focused_only(term));
        assert_eq!(
            sends.targets(b).collect::<Vec<_>>(),
            [term],
            "b sends where a does"
        );
        assert!(!sends.is_last_focused_only(b), "and the same way");
        assert!(sends.can_split(b), "to the last focused already");

        sends.add(other, a);
        sends.add(other, term);
        assert!(!sends.can_split(a), "other sends to two at once");
        assert!(
            sends.can_split(term) == sends.can_split(a),
            "the same sender"
        );
        assert!(sends.can_split(id(9)), "nothing sends to it");
    }

    #[test]
    fn a_closed_pane_is_forgotten() {
        let (term, a, b) = (id(1), id(2), id(3));
        let mut sends = Sends::default();
        sends.add(term, a);
        sends.add(term, b);
        sends.set_last_focused_only(term, true);
        sends.focused(a);
        sends.closed(a);
        assert_eq!(sends.receivers(term), [b]);
        sends.toggle(term, b);
        assert_eq!(sends.receivers(term), []);
    }
}
