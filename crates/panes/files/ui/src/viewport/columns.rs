//! What is in view of the columns: how far they are scrolled sideways, together,
//! and each folder beside the listing down its own.
//!
//! Moving to another folder glides sideways to its column, so that it is seen
//! which way the columns went. Those the move closed are kept until they are
//! out of view ([`Columns::leaving`]).

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Pixels, Point, ScrollHandle, ScrollStrategy, UniformListScrollHandle, point, px};
use termfiles_files_protocol::{Level, Levels, State};

/// How quickly a glide slows: in this time it covers all but a third (1/e) of
/// what it had left, so nearly all of its way in three times it. Slower than a
/// terminal's, which follows a wheel: this one is to be seen.
const GLIDE_PACE: Duration = Duration::from_millis(60);

#[derive(Clone, Default)]
pub(crate) struct Columns {
    /// How far they are scrolled sideways.
    pub scroll: ScrollHandle,
    /// How wide the pane was when they were last drawn; zero before.
    width: Rc<Cell<Pixels>>,
    /// Whether the listing's is to be in view once drawn.
    reveal: Rc<Cell<bool>>,
    /// The glide under way, if one is.
    glide: Rc<Cell<Option<Glide>>>,
    /// The folders beside the listing.
    levels: HashMap<PathBuf, LevelView>,
    /// Those that were to the right of what is shown now, from the left; `None`
    /// for one that was empty.
    leaving: Vec<Option<Leaving>>,
    /// Whether the last press was on another column, which the pane then moved
    /// to: see [`Self::is_second_press`].
    pub went: Rc<Cell<bool>>,
}

/// A glide, as of its last frame.
#[derive(Clone, Copy)]
struct Glide {
    at: Instant,
    /// How far it had scrolled the columns.
    left: Pixels,
    /// How far it had to go when it began.
    far: Pixels,
}

/// What is in view of a folder beside the listing.
#[derive(Clone, Default)]
struct LevelView {
    scroll: UniformListScrollHandle,
    /// The path in it that was last scrolled to, which leads to the listing.
    on: Option<PathBuf>,
}

/// A column no longer shown, and how far it was scrolled.
#[derive(Clone)]
pub(crate) struct Leaving {
    pub level: Arc<Level>,
    pub scroll: UniformListScrollHandle,
}

impl Columns {
    /// Have the listing's in view when they are next drawn, gliding there.
    pub fn reveal(&self) {
        self.reveal.set(true);
    }

    /// The pane has just begun to show columns: they start out where they belong.
    pub fn start(&self) {
        self.width.set(px(0.0));
    }

    /// The pane has moved from the folder of `was` to that of `now`. The column of
    /// each stays scrolled as it is, whichever is the listing, whose is `listing`.
    pub fn go(&mut self, listing: &mut UniformListScrollHandle, was: &State, now: &State) {
        self.leaving = self.closed(listing, was, now.levels.above.len() + 2);
        let known = self.levels.remove(&now.cwd).unwrap_or_default();
        let left = LevelView {
            scroll: std::mem::replace(listing, known.scroll),
            on: Some(now.cwd.clone()),
        };
        self.levels.insert(was.cwd.clone(), left);
        self.reveal();
    }

    /// The columns of `was` past the first `kept`, and after them those still
    /// leaving from the move before.
    fn closed(
        &self,
        listing: &UniformListScrollHandle,
        was: &State,
        kept: usize,
    ) -> Vec<Option<Leaving>> {
        let above = was.levels.above.len();
        let leaving = |level: &Arc<Level>| Leaving {
            level: level.clone(),
            scroll: self.level(&level.dir),
        };
        let closed = (kept..above + 2).map(|ix| {
            if ix == above {
                return Some(Leaving {
                    level: Arc::new(listed(was)),
                    scroll: listing.clone(),
                });
            }
            let level = was.levels.above.get(ix).or(was.levels.below.as_ref());
            level.map(leaving)
        });
        let before = if self.is_gliding() {
            &self.leaving[..]
        } else {
            &[]
        };
        let opened = kept.saturating_sub(above + 2);
        closed.chain(before.iter().skip(opened).cloned()).collect()
    }

    /// These are the folders beside the listing now. The way to it is scrolled
    /// into view in each, once it is known, and when it is another.
    pub fn show(&mut self, levels: &Levels) {
        if !self.is_gliding() {
            self.leaving.clear();
        }
        self.levels
            .retain(|dir, _| levels.iter().any(|level| level.dir == *dir));
        for level in levels.iter() {
            let view = self.levels.entry(level.dir.clone()).or_default();
            let place = level.rows.iter().position(|ix| Some(*ix) == level.on);
            if let Some(place) = place
                && view.on.as_deref() != level.on_path()
            {
                view.scroll.scroll_to_item(place, ScrollStrategy::Center);
                view.on = level.on_path().map(Path::to_path_buf);
            }
        }
    }

    /// How far the folder `dir`, beside the listing, is scrolled.
    pub fn level(&self, dir: &Path) -> UniformListScrollHandle {
        let view = self.levels.get(dir);
        view.map(|view| view.scroll.clone()).unwrap_or_default()
    }

    /// Whether they are gliding, or about to.
    fn is_gliding(&self) -> bool {
        self.reveal.get() || self.glide.get().is_some()
    }

    /// The room in view past `end`, where the columns left of those leaving end,
    /// while they glide: without it they could not be scrolled so far, and would
    /// jump back.
    pub fn room_past(&self, end: Pixels) -> Pixels {
        let left = -self.scroll.offset().x;
        if !self.is_gliding() || left <= px(0.0) {
            return px(0.0);
        }
        (left + self.width.get() - end).max(px(0.0))
    }

    /// The columns to draw in that room, from `end` on, side by side: those the
    /// last move closed, and how opaque each is. One that will be out of view at
    /// the glide's end is drawn as ever; one that would still be in view, to be
    /// gone then all at once, fades on the way. `wanted` is as in
    /// [`Self::lay_out`].
    pub fn leaving(
        &self,
        end: Pixels,
        wanted: &Range<Pixels>,
    ) -> impl Iterator<Item = (Option<&Leaving>, f32)> {
        let goal = goal(self.width.get(), wanted);
        let in_view = goal + self.width.get() - end;
        let rest = match self.glide.get() {
            Some(glide) if glide.far > px(0.0) => (goal - glide.left).abs() / glide.far,
            _ => 1.0,
        };
        let gliding = self.is_gliding();
        let columns = self.leaving.iter().filter(move |_| gliding).enumerate();
        columns.map(move |(ix, leaving)| {
            let stays = crate::view::COLUMN * ix < in_view;
            (leaving.as_ref(), if stays { rest.min(1.0) } else { 1.0 })
        })
    }

    /// How wide the pane was when they were last drawn; zero before.
    pub fn width(&self) -> Pixels {
        self.width.get()
    }

    /// The columns are being laid out in a pane `width` wide, `wanted` of what
    /// they take side by side to be in view: move them on towards it as of `now`,
    /// or all the way if they are to be `still`. Whether to draw them again: to go on,
    /// or, a glide over, without what was leaving.
    ///
    /// A pane drawn for the first time, or in another width, has them there at
    /// once. A scroll by the user ends a glide.
    ///
    /// Not by the handle's `scroll_to_item`, which goes by the width last drawn,
    /// and does nothing the first time.
    pub fn lay_out(
        &self,
        width: Pixels,
        wanted: &Range<Pixels>,
        now: Instant,
        still: bool,
    ) -> bool {
        let resized = self.width.replace(width) != width;
        let (asked, glide) = (self.reveal.take(), self.glide.take());
        let at = self.scroll.offset();
        let left = -at.x;
        let scrolled = glide.is_some_and(|glide| (glide.left - left).abs() > px(1.0));
        if !(resized || asked || glide.is_some() && !scrolled) {
            return glide.is_some();
        }
        let goal = goal(width, wanted);
        // Asked for on the way to somewhere else, it is as far as from there.
        let far = glide
            .filter(|_| !asked)
            .map_or((goal - left).abs(), |glide| glide.far);
        let elapsed = glide.map_or(Duration::ZERO, |glide| now - glide.at);
        let rest = (goal - left) * (-elapsed.as_secs_f32() / GLIDE_PACE.as_secs_f32()).exp();
        let going = !resized && !still && rest.abs() >= px(0.5);
        let left = if going { goal - rest } else { goal };
        self.scroll.set_offset(point(-left, at.y));
        self.glide
            .set(going.then_some(Glide { at: now, left, far }));
        going || glide.is_some()
    }

    /// Whether `at`, in the window, is on a folder beside the listing, as last
    /// drawn.
    pub fn on_level(&self, at: Point<Pixels>) -> bool {
        let is_on = |view: &LevelView| {
            let bounds = view.scroll.0.borrow().base_handle.bounds();
            bounds.contains(&at)
        };
        self.levels.values().any(is_on)
    }

    /// Whether a press of the left button, the `clicks`th of those in a row, is
    /// the second of a double click whose first went to another column. The
    /// columns may have been scrolled between the two, to show the one gone to,
    /// so what is under the pointer then is not what was clicked.
    pub fn is_second_press(&self, clicks: usize) -> bool {
        self.went.replace(false) && clicks == 2
    }
}

/// How far columns are scrolled in a pane `width` wide to have `wanted`, the last
/// of them, in view: from its left, where it is wider than the pane.
fn goal(width: Pixels, wanted: &Range<Pixels>) -> Pixels {
    (wanted.end - width).min(wanted.start).max(px(0.0))
}

/// The listing of `pane`, as the folder beside another it is drawn as while it
/// leaves, its cursor picked out.
fn listed(pane: &State) -> Level {
    Level {
        dir: pane.cwd.clone(),
        listing: pane.listing.clone(),
        rows: pane.rows().iter().map(|row| row.entry).collect(),
        on: pane.cursor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(16);

    /// Columns drawn once in a pane 500 wide, the last two of `end` in view.
    fn drawn(end: f32) -> (Columns, Range<Pixels>, Instant) {
        let columns = Columns::default();
        let (wanted, now) = (wanted(end), Instant::now());
        assert!(!columns.lay_out(px(500.0), &wanted, now, false), "at once");
        (columns, wanted, now)
    }

    fn wanted(end: f32) -> Range<Pixels> {
        px(end - 440.0)..px(end)
    }

    fn left(columns: &Columns) -> f32 {
        f32::from(-columns.scroll.offset().x)
    }

    #[test]
    fn a_move_glides_and_slows_to_a_stop() {
        let (columns, _, mut now) = drawn(880.0);
        assert_eq!(left(&columns), 380.0);
        let wanted = wanted(1100.0);
        columns.reveal();
        let mut at = vec![left(&columns)];
        while columns.lay_out(px(500.0), &wanted, now, false) {
            at.push(left(&columns));
            now += FRAME;
            assert!(at.len() < 100, "never over");
        }
        assert_eq!(left(&columns), 600.0);
        at.pop();
        let steps: Vec<f32> = at.windows(2).map(|at| at[1] - at[0]).collect();
        assert!((10..40).contains(&steps.len()), "{steps:?}");
        assert!(steps[1..].is_sorted_by(|a, b| a > b), "{steps:?}");
        assert!(!columns.lay_out(px(500.0), &wanted, now, false), "over");
    }

    /// Going back leaves fewer columns than are scrolled past: there is room for
    /// where they are until they are where they are to be.
    #[test]
    fn there_is_room_for_the_columns_left_until_they_are_gone() {
        let (columns, _, now) = drawn(1100.0);
        assert_eq!(columns.room_past(px(880.0)), px(0.0), "not gliding");
        columns.reveal();
        assert_eq!(columns.room_past(px(880.0)), px(220.0));
        let wanted = wanted(880.0);
        assert!(columns.lay_out(px(500.0), &wanted, now, false));
        assert!(columns.lay_out(px(500.0), &wanted, now + FRAME, false));
        let room = columns.room_past(px(880.0));
        assert!(px(0.0) < room && room < px(220.0), "{room:?}");
        columns.lay_out(px(500.0), &wanted, now + FRAME * 60, false);
        assert_eq!(columns.room_past(px(880.0)), px(0.0));
    }

    #[test]
    fn a_scroll_another_width_or_no_motion_ends_a_glide() {
        let begun = || {
            let (columns, _, now) = drawn(880.0);
            columns.reveal();
            assert!(columns.lay_out(px(500.0), &wanted(1100.0), now, false));
            (columns, wanted(1100.0), now + FRAME)
        };
        let (columns, wanted, now) = begun();
        columns.scroll.set_offset(point(px(-100.0), px(0.0)));
        columns.lay_out(px(500.0), &wanted, now, false);
        assert!(!columns.is_gliding());
        assert_eq!(left(&columns), 100.0, "where the user has it");
        let (columns, wanted, now) = begun();
        columns.lay_out(px(600.0), &wanted, now, false);
        assert!(!columns.is_gliding());
        assert_eq!(left(&columns), 500.0);
        let (columns, wanted, now) = begun();
        columns.lay_out(px(500.0), &wanted, now, true);
        assert!(!columns.is_gliding());
        assert_eq!(left(&columns), 600.0);
    }

    #[test]
    fn a_pane_too_narrow_for_both_has_the_listing_at_its_left() {
        assert_eq!(goal(px(300.0), &wanted(880.0)), px(440.0));
        assert_eq!(goal(px(2000.0), &wanted(880.0)), px(0.0));
    }
}
