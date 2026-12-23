//! Attaching a pane to others, so that it closes when any of them does, or
//! once all of them have.
//!
//! An attachment has a direction: a pane attached to another closes with
//! it, and not the other way round, so a small file pane can go with its
//! terminal while closing the file pane leaves the terminal. Two panes
//! attached to each other close together, and a ring of them (a to b, b to
//! c, c to a) closes all at once, since each close sets off the next.
//!
//! A pane that is of use only beside others, and to each of them alike (a
//! places pane beside the file panes it feeds), is attached to them all
//! together ([`When::All`]), and closes with the last. Those come and go: one
//! split in two is replaced by both ([`Attachments::split`]).
//!
//! The workspace holds them, by panel id, and hears every panel close (its
//! entity released, however that came about: a ×, the shell exiting, a
//! floating panel's close), which is where [`Attachments::closed`] is asked
//! who goes with it.

use gpui::EntityId;

/// When a pane attached to another closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// As soon as that one does.
    Any,
    /// Once that one has, and every other it is attached to this way.
    All,
}

/// Which pane closes with which.
#[derive(Clone, Debug, Default)]
pub struct Attachments {
    /// `(pane, to, when)`: `pane` closes with `to`. There is one at most from
    /// a pane to another.
    edges: Vec<(EntityId, EntityId, When)>,
}

impl Attachments {
    /// When `pane` closes with `to`; `None` if it is not attached to it.
    pub fn when(&self, pane: EntityId, to: EntityId) -> Option<When> {
        { self.edges.iter() }
            .find(|(each, other, _)| *each == pane && *other == to)
            .map(|(_, _, when)| *when)
    }

    /// Make `pane` close with `to`, or not with `None`. A pane is not
    /// attached to itself.
    pub fn set(&mut self, pane: EntityId, to: EntityId, when: Option<When>) {
        let edge = { self.edges.iter() }.position(|(each, other, _)| *each == pane && *other == to);
        match (edge, when) {
            (Some(ix), Some(when)) => self.edges[ix].2 = when,
            (Some(ix), None) => {
                self.edges.remove(ix);
            }
            (None, Some(when)) if pane != to => self.edges.push((pane, to, when)),
            (None, _) => {}
        }
    }

    /// The panes `pane` closes with, `when` they close so.
    pub fn attached_to(&self, pane: EntityId, when: When) -> impl Iterator<Item = EntityId> + '_ {
        { self.edges.iter() }
            .filter(move |(each, _, how)| *each == pane && *how == when)
            .map(|(_, to, _)| *to)
    }

    /// `pane` was split into `new`: what closes once all of several have, and
    /// `pane` is one of them, waits for `new` too.
    pub fn split(&mut self, pane: EntityId, new: EntityId) {
        let waiting: Vec<_> = { self.edges.iter() }
            .filter(|(_, to, when)| *to == pane && *when == When::All)
            .map(|(each, _, when)| (*each, new, *when))
            .collect();
        self.edges.extend(waiting);
    }

    /// Panes were copied together, each pair one and its copy: a copy closes with
    /// the copies of those its first closes with. A pane that was not copied is
    /// as [`Self::split`] has it.
    pub fn copy(&mut self, copies: &[(EntityId, EntityId)]) {
        let copy_of =
            |pane| { copies.iter() }.find_map(|(each, copy)| (*each == pane).then_some(*copy));
        let added: Vec<_> = { self.edges.iter() }
            .filter_map(|(pane, to, when)| match (copy_of(*pane), copy_of(*to)) {
                (Some(pane), Some(to)) => Some((pane, to, *when)),
                (None, Some(to)) if *when == When::All => Some((*pane, to, *when)),
                _ => None,
            })
            .collect();
        self.edges.extend(added);
    }

    /// Whether `pane` is attached to another, or another to it.
    pub fn has_any(&self, pane: EntityId) -> bool {
        { self.edges.iter() }.any(|(each, to, _)| *each == pane || *to == pane)
    }

    /// Whether `pane` closes when `closed` does, and through which panes: each
    /// closes with the one before it, `closed` first, and `pane` with the
    /// last. None are given for a pane attached to `closed` itself, and the
    /// fewest where there are several ways, and one that waits for several closes
    /// with the last of them. Nothing closes through a pane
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
            let closes = |pane| reached.iter().any(|(known, _)| *known == pane);
            let going: Vec<_> = { self.edges.iter() }
                .filter(|(panel, to, when)| {
                    let others = || {
                        self.attached_to(*panel, When::All)
                            .all(|to| to == closed || (closes(to) && !stays(to)))
                    };
                    *to == at && !closes(*panel) && (*when == When::Any || others())
                })
                .map(|(panel, _, _)| (*panel, at))
                .collect();
            reached.extend(going);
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
    /// the panes to close too: those attached to it, but one that waits for
    /// others still open. Each of those is
    /// closed in turn, and asked about in turn, so a chain closes to its end
    /// and a ring stops once every pane in it has closed.
    pub fn closed(&mut self, closed: EntityId) -> Vec<EntityId> {
        let edges = std::mem::take(&mut self.edges);
        let (gone, left): (Vec<_>, Vec<_>) =
            { edges.into_iter() }.partition(|(pane, to, _)| *pane == closed || *to == closed);
        self.edges = left;
        { gone.into_iter() }
            .filter(|(pane, _, when)| {
                let last = || self.attached_to(*pane, When::All).next().is_none();
                *pane != closed && (*when == When::Any || last())
            })
            .map(|(pane, _, _)| pane)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u64) -> EntityId {
        EntityId::from(n)
    }

    #[test]
    fn one_that_waits_for_all_closes_with_the_last() {
        let mut attachments = Attachments::default();
        attachments.set(id(1), id(2), Some(When::All));
        let none = |_| false;
        assert_eq!(attachments.way(id(2), id(1), none), Some(vec![]));

        // 2 is split into 3, and 3 into 4.
        attachments.split(id(2), id(3));
        attachments.split(id(3), id(4));
        assert_eq!(
            attachments.way(id(2), id(1), none),
            None,
            "3 and 4 are left"
        );
        assert_eq!(attachments.closed(id(3)), []);
        assert_eq!(attachments.closed(id(2)), []);
        assert_eq!(attachments.closed(id(4)), [id(1)]);

        // Waiting for some does not keep it from closing with another.
        attachments.set(id(1), id(2), Some(When::All));
        attachments.set(id(1), id(3), Some(When::All));
        attachments.set(id(1), id(4), Some(When::Any));
        assert_eq!(attachments.closed(id(4)), [id(1)]);

        // 3 closes with 2, which leaves 1 none to wait for.
        attachments.set(id(3), id(2), Some(When::Any));
        assert_eq!(attachments.way(id(2), id(1), none), Some(vec![id(3)]));
        let third = |pane| pane == id(3);
        assert_eq!(attachments.way(id(2), id(1), third), None, "3 stays");
    }

    #[test]
    fn panes_copied_together_close_with_each_other() {
        let mut attachments = Attachments::default();
        attachments.set(id(1), id(2), Some(When::All));
        attachments.set(id(2), id(9), Some(When::Any));
        attachments.copy(&[(id(1), id(11)), (id(2), id(12))]);
        assert_eq!(attachments.when(id(11), id(12)), Some(When::All));
        assert_eq!(attachments.when(id(1), id(12)), None, "each its own");
        assert_eq!(attachments.when(id(12), id(9)), None, "not copied");
        assert_eq!(attachments.closed(id(2)), [id(1)]);
        assert_eq!(attachments.closed(id(12)), [id(11)]);
    }

    #[test]
    fn a_split_is_not_what_a_pane_closing_with_any_waits_for() {
        let mut attachments = Attachments::default();
        attachments.set(id(1), id(2), Some(When::Any));
        attachments.split(id(2), id(3));
        assert_eq!(attachments.when(id(1), id(3)), None);
        assert_eq!(attachments.closed(id(2)), [id(1)]);
    }

    #[test]
    fn the_way_a_close_goes_is_the_shortest_and_stops_at_a_pane_that_stays() {
        let mut attachments = Attachments::default();
        // 4 closes with 3, that with 2, and that with 1.
        for (panel, to) in [(4, 3), (3, 2), (2, 1)] {
            attachments.set(id(panel), id(to), Some(When::Any));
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
        attachments.set(id(3), id(1), Some(When::Any));
        assert_eq!(attachments.way(id(1), id(4), none), Some(vec![id(3)]));
        attachments.set(id(1), id(4), Some(When::Any));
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
        attachments.set(id(1), id(2), Some(When::Any));
        attachments.set(id(1), id(1), Some(When::Any));
        assert_eq!(attachments.closed(id(1)), [], "nothing is attached to 1");
        attachments.set(id(1), id(2), Some(When::Any));
        assert_eq!(attachments.closed(id(2)), [id(1)]);
        assert_eq!(attachments.closed(id(1)), [], "forgotten once it went");
    }

    #[test]
    fn a_ring_closes_one_by_one_and_stops() {
        let mut attachments = Attachments::default();
        attachments.set(id(1), id(2), Some(When::Any));
        attachments.set(id(2), id(3), Some(When::Any));
        attachments.set(id(3), id(1), Some(When::Any));
        assert_eq!(attachments.closed(id(1)), [id(3)]);
        assert_eq!(attachments.closed(id(3)), [id(2)]);
        assert_eq!(attachments.closed(id(2)), [], "1 is closed already");
    }

    #[test]
    fn toggling_attaches_and_detaches() {
        let mut attachments = Attachments::default();
        attachments.set(id(1), id(2), Some(When::All));
        assert_eq!(attachments.when(id(1), id(2)), Some(When::All));
        assert_eq!(attachments.when(id(2), id(1)), None, "one way");
        attachments.set(id(1), id(2), Some(When::Any));
        assert_eq!(attachments.when(id(1), id(2)), Some(When::Any));
        attachments.set(id(1), id(2), None);
        assert_eq!(attachments.when(id(1), id(2)), None);
    }
}
