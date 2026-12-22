//! Feeding a pane's directory, or the entry under a file pane's cursor, to
//! other panes, one way: they follow it, and it does not follow them.
//!
//! A pane has any number of feeds, each of one kind ([`Feed`]) to some
//! panes, and each says which of them it reaches: all of them, or only the
//! one that had focus last. So two file panes in different directories can
//! both feed their directory to one terminal, which goes to whichever was
//! focused last, while the terminal feeds its own only to the one of the two
//! focused last, and the other stays where it is; and a file pane can feed
//! the entry under its cursor to a preview beside.
//!
//! A pane feeds its directory both when it moves by itself and when it
//! gains focus, so focusing a pane brings the panes it feeds round to it (a
//! terminal still waiting to move as asked feeds where it is going, not
//! where its shell still is). A file pane feeds the entry under its cursor as
//! the user moves the cursor, and as it gains focus. A pane that moved
//! because it was fed does not feed that on, as with links (see
//! [`super::link`]): nothing bounces back, even between two panes that feed
//! each other.
//!
//! Feeds sit beside links rather than replacing them: a link is the common
//! case of every pane following every other, and a feed the exception that
//! needs a direction.

use gpui::EntityId;

pub use crate::layout::Feed;

/// Which of the panes a feed names it reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Every one.
    All,
    /// Only the one that had focus last.
    LastFocused,
}

/// One feed: `from` feeds `what` to the panes `to`, as `reach` says.
#[derive(Clone, Debug, PartialEq)]
pub struct FeedGroup {
    pub from: EntityId,
    pub what: Feed,
    pub to: Vec<EntityId>,
    pub reach: Reach,
}

/// Every pane's feeds, and which pane had focus when.
#[derive(Debug, Default)]
pub struct Feeds {
    /// In the order made: a pane's feeds are saved in it.
    groups: Vec<FeedGroup>,
    /// Every pane that has had focus, the most recent last.
    focused: Vec<EntityId>,
}

impl Feeds {
    /// Make `from` feed `what` to `to`, reaching them as `reach` says. A
    /// pane does not feed itself.
    pub fn add(&mut self, from: EntityId, what: Feed, to: Vec<EntityId>, reach: Reach) {
        let mut to: Vec<EntityId> = to.into_iter().filter(|each| *each != from).collect();
        to.dedup();
        if !to.is_empty() {
            self.groups.push(FeedGroup {
                from,
                what,
                to,
                reach,
            });
        }
    }

    /// `from`'s feeds, in the order made.
    pub fn of(&self, from: EntityId) -> impl Iterator<Item = &FeedGroup> + '_ {
        self.groups.iter().filter(move |group| group.from == from)
    }

    /// How `from` feeds `what` to `to`, if it does.
    pub fn reach(&self, from: EntityId, what: Feed, to: EntityId) -> Option<Reach> {
        self.of(from)
            .find(|group| group.what == what && group.to.contains(&to))
            .map(|group| group.reach)
    }

    /// What `from` feeds to `to`, each kind once: always, where any feed of
    /// it is.
    pub fn between(&self, from: EntityId, to: EntityId) -> Vec<(Feed, Reach)> {
        let reached = |what| {
            let mut ways = self
                .of(from)
                .filter(|group| group.what == what && group.to.contains(&to))
                .map(|group| group.reach);
            let first = ways.next()?;
            let always = first == Reach::All || ways.any(|reach| reach == Reach::All);
            Some((what, if always { Reach::All } else { first }))
        };
        Feed::ALL.into_iter().filter_map(reached).collect()
    }

    /// Whether `pane` feeds another, or another feeds it.
    pub fn has_any(&self, pane: EntityId) -> bool {
        self.groups
            .iter()
            .any(|group| group.from == pane || group.to.contains(&pane))
    }

    /// Make `from` feed `what` to `to` as `reach` says, or not at all: in
    /// its first feed of `what` that reaches that way, or a new one.
    pub fn set(&mut self, from: EntityId, what: Feed, to: EntityId, reach: Option<Reach>) {
        for group in &mut self.groups {
            if group.from == from && group.what == what {
                group.to.retain(|each| *each != to);
            }
        }
        if let Some(reach) = reach
            && from != to
        {
            let joined = self
                .groups
                .iter_mut()
                .find(|group| group.from == from && group.what == what && group.reach == reach);
            match joined {
                Some(group) => group.to.push(to),
                None => self.add(from, what, vec![to], reach),
            }
        }
        self.groups.retain(|group| !group.to.is_empty());
    }

    /// Whether `pane` can be split (see `Workspace::split`): every feed that
    /// reaches it reaches the last focused only already, or reaches it
    /// alone, so turning it to the last focused changes nothing it meant. A
    /// feed reaching two or more at once wants them all to follow, which a
    /// split would undo.
    pub fn can_split(&self, panel: EntityId) -> bool {
        self.groups
            .iter()
            .filter(|group| group.to.contains(&panel))
            .all(|group| group.reach == Reach::LastFocused || group.to.len() < 2)
    }

    /// `pane` was split into `new`, which takes its place in the feeds both
    /// ways: every feed reaching `pane` reaches `new` too, only the one of
    /// the two focused last, and `new` feeds what `pane` does, the same way.
    pub fn split(&mut self, panel: EntityId, new: EntityId) {
        for group in &mut self.groups {
            if group.to.contains(&panel) && group.from != new {
                group.to.push(new);
                group.reach = Reach::LastFocused;
            }
        }
        let copies: Vec<FeedGroup> = self.of(panel).cloned().collect();
        for group in copies {
            self.add(new, group.what, group.to, group.reach);
        }
    }

    /// Whether the panes `panes` can be copied together: as [`Self::can_split`],
    /// for what others feed them.
    pub fn can_copy(&self, panes: &[EntityId]) -> bool {
        { self.groups.iter() }
            .filter(|group| !panes.contains(&group.from))
            .filter(|group| group.to.iter().any(|to| panes.contains(to)))
            .all(|group| group.reach == Reach::LastFocused || group.to.len() < 2)
    }

    /// Panes were copied together, each pair one and its copy. What one feeds
    /// another of them, its copy feeds the other's; what goes between them and
    /// panes that were not copied is as [`Self::split`] has it.
    pub fn copy(&mut self, copies: &[(EntityId, EntityId)]) {
        let copy_of =
            |pane| { copies.iter() }.find_map(|(each, copy)| (*each == pane).then_some(*copy));
        let mut added = Vec::new();
        for group in &mut self.groups {
            if let Some(from) = copy_of(group.from) {
                let to = { group.to.iter() }
                    .map(|to| copy_of(*to).unwrap_or(*to))
                    .collect();
                added.push((from, group.what, to, group.reach));
                continue;
            }
            let new: Vec<EntityId> = { group.to.iter() }.filter_map(|to| copy_of(*to)).collect();
            if !new.is_empty() {
                group.to.extend(new);
                group.reach = Reach::LastFocused;
            }
        }
        for (from, what, to, reach) in added {
            self.add(from, what, to, reach);
        }
    }

    /// Of the panes `among` allows, the one that had focus most
    /// recently, if any has.
    pub fn most_recent(&self, among: impl Fn(EntityId) -> bool) -> Option<EntityId> {
        self.focused
            .iter()
            .rev()
            .copied()
            .find(|panel| among(*panel))
    }

    /// `pane` has just gained focus.
    pub fn focused(&mut self, panel: EntityId) {
        self.focused.retain(|each| *each != panel);
        self.focused.push(panel);
    }

    /// The panes `from`'s `what` reaches: of each of its feeds of it, every
    /// pane, or the one focused most recently — the first, while none has
    /// been.
    pub fn receivers(&self, from: EntityId, what: Feed) -> Vec<EntityId> {
        let mut receivers = Vec::new();
        for group in self.of(from).filter(|group| group.what == what) {
            let reached: Vec<EntityId> = match group.reach {
                Reach::All => group.to.clone(),
                Reach::LastFocused => self
                    .most_recent(|panel| group.to.contains(&panel))
                    .or(group.to.first().copied())
                    .into_iter()
                    .collect(),
            };
            for to in reached {
                if !receivers.contains(&to) {
                    receivers.push(to);
                }
            }
        }
        receivers
    }

    /// `closed` has closed: forget everything about it.
    pub fn closed(&mut self, closed: EntityId) {
        self.groups.retain(|group| group.from != closed);
        for group in &mut self.groups {
            group.to.retain(|each| *each != closed);
        }
        self.groups.retain(|group| !group.to.is_empty());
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
    fn a_feed_reaches_every_pane_or_the_last_focused() {
        let (term, a, b, c) = (id(1), id(2), id(3), id(4));
        let mut feeds = Feeds::default();
        feeds.add(term, Feed::Dir, vec![a, b, term], Reach::LastFocused);
        feeds.add(term, Feed::Dir, vec![c], Reach::All);
        assert_eq!(
            feeds.receivers(term, Feed::Dir),
            [a, c],
            "none focused yet: the first of the two, and c always; not itself"
        );
        assert_eq!(feeds.receivers(a, Feed::Dir), [], "one way");
        feeds.focused(b);
        feeds.focused(term);
        assert_eq!(feeds.receivers(term, Feed::Dir), [b, c], "b had focus last");
        assert_eq!(feeds.receivers(term, Feed::Cursor), [], "no cursor fed");
    }

    #[test]
    fn a_pane_is_set_to_be_fed_one_way_or_not_at_all() {
        let (files, a, b, pv) = (id(1), id(2), id(3), id(4));
        let mut feeds = Feeds::default();
        feeds.set(files, Feed::Dir, a, Some(Reach::All));
        feeds.set(files, Feed::Dir, b, Some(Reach::LastFocused));
        feeds.set(files, Feed::Cursor, pv, Some(Reach::All));
        assert_eq!(feeds.reach(files, Feed::Dir, a), Some(Reach::All));
        assert_eq!(feeds.reach(files, Feed::Dir, b), Some(Reach::LastFocused));
        assert_eq!(
            feeds.reach(files, Feed::Dir, pv),
            None,
            "only the entry under its cursor"
        );

        feeds.set(files, Feed::Dir, a, Some(Reach::LastFocused));
        let groups: Vec<_> = feeds.of(files).collect();
        assert_eq!(groups.len(), 2, "a moved over, and the empty feed gone");
        assert_eq!(groups[0].to, [b, a]);
        feeds.set(files, Feed::Dir, b, None);
        feeds.set(files, Feed::Dir, a, None);
        assert_eq!(feeds.of(files).count(), 1, "the file feed is left");
    }

    #[test]
    fn what_is_between_two_panes_is_said_once_each_way() {
        let (files, term, pv) = (id(1), id(2), id(3));
        let mut feeds = Feeds::default();
        feeds.add(files, Feed::Cursor, vec![pv], Reach::LastFocused);
        feeds.add(files, Feed::Dir, vec![pv, term], Reach::LastFocused);
        feeds.add(files, Feed::Dir, vec![pv], Reach::All);
        assert_eq!(
            feeds.between(files, pv),
            [(Feed::Dir, Reach::All), (Feed::Cursor, Reach::LastFocused)],
            "a feed that always reaches it outdoes one that may not"
        );
        assert_eq!(feeds.between(pv, files), [], "one way");
        assert!(feeds.has_any(files) && feeds.has_any(pv));
        assert!(!feeds.has_any(id(9)));
    }

    #[test]
    fn a_split_takes_the_panes_place_both_ways() {
        let (term, a, b, other) = (id(1), id(2), id(3), id(4));
        let mut feeds = Feeds::default();
        feeds.add(term, Feed::Dir, vec![a], Reach::All);
        feeds.add(a, Feed::Dir, vec![term], Reach::All);
        assert!(feeds.can_split(a), "term feeds a alone");
        feeds.split(a, b);
        let term_feeds: Vec<_> = feeds.of(term).collect();
        assert_eq!(term_feeds[0].to, [a, b]);
        assert_eq!(term_feeds[0].reach, Reach::LastFocused);
        let b_feeds: Vec<_> = feeds.of(b).collect();
        assert_eq!(b_feeds[0].to, [term], "b feeds where a does");
        assert_eq!(b_feeds[0].reach, Reach::All, "and the same way");
        assert!(feeds.can_split(b), "to the last focused already");

        feeds.add(other, Feed::Dir, vec![a, term], Reach::All);
        assert!(!feeds.can_split(a), "other feeds two at once");
        assert!(feeds.can_split(id(9)), "nothing feeds it");
    }

    #[test]
    fn panes_copied_together_feed_each_other_as_the_first_do() {
        let (places, files, term, outside) = (id(1), id(2), id(3), id(4));
        let (places2, files2) = (id(11), id(12));
        let mut feeds = Feeds::default();
        feeds.add(places, Feed::Dir, vec![files], Reach::All);
        feeds.add(files, Feed::Dir, vec![term], Reach::All);
        feeds.add(outside, Feed::Dir, vec![files], Reach::All);
        assert!(feeds.can_copy(&[places, files]));
        feeds.copy(&[(places, places2), (files, files2)]);
        assert_eq!(feeds.receivers(places, Feed::Dir), [files], "as before");
        assert_eq!(feeds.receivers(places2, Feed::Dir), [files2]);
        assert_eq!(feeds.receivers(files2, Feed::Dir), [term], "not copied");
        let from_outside: Vec<_> = feeds.of(outside).collect();
        assert_eq!(from_outside[0].to, [files, files2]);
        assert_eq!(from_outside[0].reach, Reach::LastFocused);

        feeds.add(outside, Feed::Dir, vec![places, term], Reach::All);
        assert!(!feeds.can_copy(&[places, files]), "it feeds two at once");
        assert!(feeds.can_copy(&[outside, places, term]), "all of them");
    }

    #[test]
    fn a_closed_pane_is_forgotten() {
        let (term, a, b) = (id(1), id(2), id(3));
        let mut feeds = Feeds::default();
        feeds.add(term, Feed::Dir, vec![a, b], Reach::LastFocused);
        feeds.add(a, Feed::Dir, vec![term], Reach::All);
        feeds.focused(a);
        feeds.closed(a);
        assert_eq!(feeds.receivers(term, Feed::Dir), [b]);
        assert_eq!(feeds.of(a).count(), 0);
        feeds.closed(b);
        assert_eq!(feeds.of(term).count(), 0, "a feed reaching nothing goes");
    }
}
