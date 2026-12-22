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
pub struct Attachments {
    /// `(pane, to)`: `pane` closes when `to` does.
    edges: Vec<(EntityId, EntityId)>,
}

impl Attachments {
    pub fn is_attached(&self, panel: EntityId, to: EntityId) -> bool {
        self.edges.contains(&(panel, to))
    }

    /// Make `pane` close with `to`. A pane is not attached to itself.
    pub fn attach(&mut self, panel: EntityId, to: EntityId) {
        if panel != to && !self.is_attached(panel, to) {
            self.edges.push((panel, to));
        }
    }

    /// Attach `pane` to `to`, or undo it if it was.
    pub fn toggle(&mut self, panel: EntityId, to: EntityId) {
        if self.is_attached(panel, to) {
            self.edges.retain(|edge| *edge != (panel, to));
        } else {
            self.attach(panel, to);
        }
    }

    /// The panes `pane` closes with.
    pub fn attached_to(&self, panel: EntityId) -> impl Iterator<Item = EntityId> + '_ {
        self.edges
            .iter()
            .filter(move |(each, _)| *each == panel)
            .map(|(_, to)| *to)
    }

    /// Whether `pane` is attached to another, or another to it.
    pub fn has_any(&self, pane: EntityId) -> bool {
        { self.edges.iter() }.any(|(panel, to)| *panel == pane || *to == pane)
    }

    /// Whether `pane` closes when `closed` does, and through which panes: each
    /// closes with the one before it, `closed` first, and `pane` with the
    /// last. None are given for a pane attached to `closed` itself, and the
    /// fewest where there are several ways. Nothing closes through a pane
    /// that `stays`, though that pane itself is found.
    pub fn way(
        &self,
        closed: EntityId,
        pane: EntityId,
        stays: impl Fn(EntityId) -> bool,
    ) -> Option<Vec<EntityId>> {
        // Each pane reached, with the one it closes with; nearest first.
        let mut reached = vec![(closed, closed)];
        let mut next = 0;
        while let Some((at, _)) = reached.get(next).copied() {
            next += 1;
            if at != closed && stays(at) {
                continue;
            }
            for (panel, to) in &self.edges {
                if *to == at && !reached.iter().any(|(known, _)| known == panel) {
                    reached.push((*panel, at));
                }
            }
        }
        let before = |pane| {
            let (_, before) = reached.iter().find(|(known, _)| *known == pane)?;
            Some(*before)
        };
        let mut between = Vec::new();
        let mut at = before(pane)?;
        while at != closed {
            between.insert(0, at);
            at = before(at)?;
        }
        Some(between)
    }

    /// `closed` has closed: forget every attachment it was in, and hand back
    /// the panes attached to it, which are to close too. Each of those is
    /// closed in turn, and asked about in turn, so a chain closes to its end
    /// and a ring stops once every pane in it has closed.
    pub fn closed(&mut self, closed: EntityId) -> Vec<EntityId> {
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
    fn the_way_a_close_goes_is_the_shortest_and_stops_at_a_pane_that_stays() {
        let mut attachments = Attachments::default();
        // 4 closes with 3, that with 2, and that with 1.
        for (panel, to) in [(4, 3), (3, 2), (2, 1)] {
            attachments.attach(id(panel), id(to));
        }
        let none = |_| false;
        assert_eq!(attachments.way(id(1), id(2), none), Some(vec![]));
        assert_eq!(
            attachments.way(id(1), id(4), none),
            Some(vec![id(2), id(3)])
        );
        assert_eq!(attachments.way(id(4), id(1), none), None, "one way");
        let third = |pane| pane == id(3);
        assert_eq!(attachments.way(id(1), id(3), third), Some(vec![id(2)]));
        assert_eq!(attachments.way(id(1), id(4), third), None);
        attachments.attach(id(3), id(1));
        assert_eq!(attachments.way(id(1), id(4), none), Some(vec![id(3)]));
        attachments.attach(id(1), id(4));
        assert_eq!(
            attachments.way(id(4), id(3), none),
            Some(vec![id(1)]),
            "a ring"
        );
        assert!(attachments.has_any(id(1)) && !attachments.has_any(id(5)));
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
