//! Attaching a pane to others, so that it closes when any of them does.
//!
//! An attachment has a direction: a pane attached to another closes with
//! it, and not the other way round, so a small file pane can go with its
//! terminal while closing the file pane leaves the terminal. Two panes
//! attached to each other close together, and a ring of them (a to b, b to
//! c, c to a) closes all at once, since each close sets off the next.
//!
//! The workspace holds them, by panel id, and hears every panel close (its
//! entity released, however that came about: a ×, the shell exiting, a
//! floating panel's close), which is where [`Attachments::closed`] is asked
//! who goes with it.

use gpui::EntityId;

/// Which pane closes with which.
#[derive(Debug, Default)]
pub(super) struct Attachments {
    /// `(pane, to)`: `pane` closes when `to` does.
    edges: Vec<(EntityId, EntityId)>,
}

impl Attachments {
    pub(super) fn is_attached(&self, panel: EntityId, to: EntityId) -> bool {
        self.edges.contains(&(panel, to))
    }

    /// Make `pane` close with `to`. A pane is not attached to itself.
    pub(super) fn attach(&mut self, panel: EntityId, to: EntityId) {
        if panel != to && !self.is_attached(panel, to) {
            self.edges.push((panel, to));
        }
    }

    /// Attach `pane` to `to`, or undo it if it was.
    pub(super) fn toggle(&mut self, panel: EntityId, to: EntityId) {
        if self.is_attached(panel, to) {
            self.edges.retain(|edge| *edge != (panel, to));
        } else {
            self.attach(panel, to);
        }
    }

    /// The panes `pane` closes with.
    pub(super) fn attached_to(&self, panel: EntityId) -> impl Iterator<Item = EntityId> + '_ {
        self.edges
            .iter()
            .filter(move |(each, _)| *each == panel)
            .map(|(_, to)| *to)
    }

    /// `closed` has closed: forget every attachment it was in, and hand back
    /// the panes attached to it, which are to close too. Each of those is
    /// closed in turn, and asked about in turn, so a chain closes to its end
    /// and a ring stops once every pane in it has closed.
    pub(super) fn closed(&mut self, closed: EntityId) -> Vec<EntityId> {
        let going = self
            .edges
            .iter()
            .filter(|(_, to)| *to == closed)
            .map(|(panel, _)| *panel)
            .collect();
        self.edges
            .retain(|(panel, to)| *panel != closed && *to != closed);
        going
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> EntityId {
        EntityId::from(n)
    }

    #[test]
    fn a_closing_pane_takes_what_is_attached_to_it_only() {
        let mut attachments = Attachments::default();
        attachments.attach(id(1), id(2));
        attachments.attach(id(1), id(1));
        assert_eq!(attachments.closed(id(1)), [], "nothing is attached to 1");
        attachments.attach(id(1), id(2));
        assert_eq!(attachments.closed(id(2)), [id(1)]);
        assert_eq!(attachments.closed(id(1)), [], "forgotten once it went");
    }

    #[test]
    fn a_ring_closes_one_by_one_and_stops() {
        let mut attachments = Attachments::default();
        attachments.attach(id(1), id(2));
        attachments.attach(id(2), id(3));
        attachments.attach(id(3), id(1));
        assert_eq!(attachments.closed(id(1)), [id(3)]);
        assert_eq!(attachments.closed(id(3)), [id(2)]);
        assert_eq!(attachments.closed(id(2)), [], "1 is closed already");
    }

    #[test]
    fn toggling_attaches_and_detaches() {
        let mut attachments = Attachments::default();
        attachments.toggle(id(1), id(2));
        assert!(attachments.is_attached(id(1), id(2)));
        assert!(!attachments.is_attached(id(2), id(1)), "one way");
        attachments.toggle(id(1), id(2));
        assert!(!attachments.is_attached(id(1), id(2)));
    }
}
