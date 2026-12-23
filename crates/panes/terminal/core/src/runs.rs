//! How long each command ran, and the status it ended with, by the shell's marks
//! (see [`crate::shell_marks`]). The emulator keeps neither. What was run is kept
//! by the first row of its block.

use std::collections::VecDeque;
use std::time::Instant;

use libghostty_vt::screen::TrackedGridRef;
use termfiles_terminal_protocol::Run;

use crate::vt::tracked_row;

/// A command run.
struct Kept {
    /// The first cell of its block.
    block: TrackedGridRef,
    started: Instant,
    ended: Option<Run>,
}

/// The commands run, from the top of the scrollback down.
#[derive(Default)]
pub struct Runs {
    kept: VecDeque<Kept>,
    /// Whether the shell has said that a command ended.
    marks_ends: bool,
}

impl Runs {
    /// A command started at `at`, in the block whose first cell is `block`.
    pub fn start(&mut self, block: TrackedGridRef, at: Instant) {
        let row = tracked_row(&block);
        // Of another command there, or further down, the screen was cleared.
        while self
            .kept
            .back()
            .is_some_and(|last| tracked_row(&last.block).is_none_or(|last| Some(last) >= row))
        {
            self.kept.pop_back();
        }
        self.kept.push_back(Kept {
            block,
            started: at,
            ended: None,
        });
    }

    /// The command started last ended, at `at`. Returns whether there is one: the mark
    /// is also sent by a shell run from another, as it goes back to that, and
    /// by some at a prompt left with Ctrl+C.
    pub fn end(&mut self, status: Option<i32>, at: Instant) -> bool {
        self.marks_ends = true;
        match self.kept.back_mut() {
            Some(last) if last.ended.is_none() => {
                last.ended = Some(Run {
                    took: at.saturating_duration_since(last.started),
                    status,
                });
                true
            }
            _ => false,
        }
    }

    /// Whether the shell says when a command ends, as far as is known.
    pub fn marks_ends(&self) -> bool {
        self.marks_ends
    }

    /// How the command of the block that starts at row `block` of the screen
    /// ran, if it has ended.
    pub fn of(&self, block: usize) -> Option<Run> {
        let row = |kept: &Kept| tracked_row(&kept.block);
        let at = self.kept.partition_point(|kept| row(kept) < Some(block));
        let kept = self.kept.get(at).filter(|kept| row(kept) == Some(block))?;
        kept.ended
    }

    /// When the command of the block that starts at row `block` of the screen
    /// started, if it is running: only the one started last can be.
    pub fn running(&self, block: usize) -> Option<Instant> {
        let last = self.kept.back()?;
        (last.ended.is_none() && tracked_row(&last.block) == Some(block)).then_some(last.started)
    }

    /// Let go of those the emulator has let go of the rows of: the oldest.
    pub fn drop_lost(&mut self) {
        while self
            .kept
            .front()
            .is_some_and(|first| tracked_row(&first.block).is_none())
        {
            self.kept.pop_front();
        }
    }

    /// The cells the commands are kept by.
    pub fn cells(&mut self) -> impl Iterator<Item = &mut TrackedGridRef> {
        self.kept.iter_mut().map(|kept| &mut kept.block)
    }
}
