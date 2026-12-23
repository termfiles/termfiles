//! Following an output as it is printed, to be saved as a file: all of it,
//! also what is dropped from the scrollback on the way.
//!
//! A row can be drawn over for as long as it is on the emulator's own screen,
//! as a progress bar is. Once it has gone into the scrollback it stays as it
//! is, and is taken down ([`Following::settled`]) before anything can drop
//! it. What is still on the screen is told apart, as it may change.

use libghostty_vt::screen::{GridRef, Screen as ActiveScreen, TrackedGridRef};
use libghostty_vt::selection::Selection;
use libghostty_vt::terminal::{Point, PointCoordinate, PointSpace};
use termfiles_terminal_protocol::{Followed, Printed};

use super::{Vt, tracked_row};
use crate::layout::Span;

/// An output being followed.
pub(super) struct Following {
    id: u64,
    /// The first cell not taken down yet.
    pub(super) next: TrackedGridRef,
    /// The lines taken down since they were last asked for.
    settled: String,
    /// Whether all of it is taken down, its command having ended.
    ended: bool,
}

impl Vt {
    /// Follow the output at this row of the view, or with `None` the last
    /// command's. One that is whole already is taken down at once.
    pub fn follow(&mut self, row: Option<u16>) -> Option<Followed> {
        let y = match row {
            Some(row) => self.pointed().rows.get(usize::from(row))?.pressed()?,
            None => self.last_output_row()?,
        };
        let output = self.output_at(y)?;
        let text = self.text_of(Some(&output))?;
        let next = self.track(&output.start())?;
        let first = tracked_row(&next)?;
        let commands = self.commands(self.end(self.total_rows()));
        let index = commands
            .iter()
            .position(|command| command.rows.contains(first))?;
        let ended =
            index + 1 < commands.len() || self.runs.of(commands[index].rows.first).is_some();
        self.follows += 1;
        let mut following = Following {
            id: self.follows,
            next,
            settled: if ended { text + "\n" } else { String::new() },
            ended,
        };
        if !ended {
            self.take_down(&mut following);
        }
        let followed = Followed {
            id: following.id,
            ended: following.ended,
        };
        self.following.push(following);
        Some(followed)
    }

    /// Stop following an output.
    pub fn unfollow(&mut self, id: u64) {
        self.following.retain(|following| following.id != id);
    }

    /// Whether the output at this row of the view is followed, and still
    /// printed.
    pub fn is_followed(&self, row: u16) -> bool {
        let view = self.pointed();
        let y = { view.rows.get(usize::from(row)) }.and_then(|shown| shown.pressed());
        let output = y.and_then(|y| self.printed_rows(y));
        output.is_some_and(|output| {
            self.following.iter().any(|following| {
                !following.ended
                    && tracked_row(&following.next).is_some_and(|next| output.contains(next))
            })
        })
    }

    /// What a followed output has printed since this was last asked; `None`
    /// for one that is not followed.
    pub fn take_printed(&mut self, id: u64) -> Option<Printed> {
        self.settle_followed();
        let following = self.following.iter_mut().find(|it| it.id == id)?;
        let (settled, ended) = (std::mem::take(&mut following.settled), following.ended);
        let following = self.following.iter().find(|it| it.id == id)?;
        let rest = if ended { None } else { self.rest_of(following) };
        if ended {
            self.unfollow(id);
        }
        Some(Printed {
            settled,
            rest: rest.map_or_else(String::new, |rest| rest + "\n"),
            ended,
        })
    }

    /// Take down what has gone into the scrollback of the outputs followed.
    pub(super) fn settle_followed(&mut self) {
        self.each_following(Self::take_down);
    }

    /// The command started last has ended, with nothing printed after it yet.
    pub(super) fn end_followed(&mut self) {
        self.each_following(|vt, following| {
            vt.take_down_rest(following, vt.end(vt.total_rows()).checked_sub(1));
        });
    }

    /// Another command starts: those before it have ended, if the shell did not
    /// say so.
    pub(super) fn end_followed_before(&mut self) {
        self.each_following(|vt, following| {
            let last = vt.last_of_block(following);
            vt.take_down_rest(following, last);
        });
    }

    fn each_following(&mut self, take_down: impl Fn(&mut Self, &mut Following)) {
        let mut all = std::mem::take(&mut self.following);
        for following in all.iter_mut().filter(|following| !following.ended) {
            take_down(self, following);
        }
        self.following = all;
    }

    fn take_down(&mut self, following: &mut Following) {
        // A program with a screen of its own prints nothing to the output.
        if !matches!(self.terminal.active_screen(), Ok(ActiveScreen::Primary)) {
            return;
        }
        let top = self.active_top();
        let Some(next) = tracked_row(&following.next) else {
            // The scrollback was cleared: what is left is on the screen.
            if let Some(next) = self.track_row(top) {
                following.next = next;
            }
            return;
        };
        // Whole lines, up to one with text on it: the empty ones after it may
        // be the end of the output, where they are left out.
        let last = (next..top)
            .rev()
            .find(|&y| !self.continues_line(y + 1) && self.text_in(y, y).is_some());
        let Some(last) = last else {
            return;
        };
        let (Some(text), Some(after)) = (
            self.text_from(&following.next, last),
            self.track_row(last + 1),
        ) else {
            return;
        };
        following.settled += &text;
        following.settled.push('\n');
        following.next = after;
    }

    /// Take down all that is left, up to row `last`, of an output that has ended.
    fn take_down_rest(&mut self, following: &mut Following, last: Option<usize>) {
        let rest = last.and_then(|last| self.text_from(&following.next, last));
        if let Some(rest) = rest {
            following.settled += &rest;
            following.settled.push('\n');
        }
        following.ended = true;
    }

    /// What is not taken down of an output still printed, as it is now.
    fn rest_of(&self, following: &Following) -> Option<String> {
        // A prompt after it says that it has ended only if the shell does not:
        // libghostty (0.2.2) leaves the mark of one on a row it takes from the
        // scrollback as that is cleared.
        let last = if self.runs.marks_ends() {
            self.end(self.total_rows()).checked_sub(1)?
        } else {
            self.last_of_block(following)?
        };
        self.text_from(&following.next, last)
    }

    /// The last row of the block that an output followed is in.
    fn last_of_block(&self, following: &Following) -> Option<usize> {
        let next = tracked_row(&following.next)?;
        Some(self.printed_rows(next)?.last)
    }

    /// The rows of the output that row `y` of the screen is in, blank or not.
    pub(super) fn printed_rows(&self, y: usize) -> Option<Span> {
        self.commands(self.end(self.total_rows()))
            .iter()
            .filter_map(|command| command.output)
            .find(|output| output.contains(y))
    }

    /// The text from a cell to the end of row `last`.
    fn text_from(&self, first: &TrackedGridRef, last: usize) -> Option<String> {
        let start = first.point(PointSpace::Screen).ok().flatten()?;
        if last < start.y as usize {
            return None;
        }
        let end = PointCoordinate {
            x: self.terminal.cols().ok()?.checked_sub(1)?,
            y: u32::try_from(last).ok()?,
        };
        let selection = Selection::new(self.cell(start)?, self.cell(end)?, false);
        self.text_of(Some(&selection))
    }

    /// The text of rows `first` to `last`, if there is any but spaces.
    fn text_in(&self, first: usize, last: usize) -> Option<String> {
        let text = self.text_from(&self.track_row(first)?, last)?;
        (!text.trim().is_empty()).then_some(text)
    }

    pub(super) fn cell(&self, at: PointCoordinate) -> Option<GridRef<'_>> {
        self.terminal.grid_ref(Point::Screen(at)).ok()
    }

    fn track(&self, cell: &GridRef<'_>) -> Option<TrackedGridRef> {
        let at = self
            .terminal
            .point_from_grid_ref(cell, PointSpace::Screen)
            .ok()??;
        self.terminal.track_grid_ref(Point::Screen(at)).ok()
    }
}
