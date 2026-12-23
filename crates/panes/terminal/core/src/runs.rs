//! How long each command ran, and the status it ended with, from the shell's
//! marks (OSC 133): `C` as a command starts, and `D;<status>` as it ends.
//!
//! The emulator keeps neither, so the marks are looked for in the output on
//! its way there ([`RunMarks`]); what was run is kept by the first row of its
//! block ([`Runs`]).

use std::collections::VecDeque;
use std::time::Instant;

use libghostty_vt::screen::TrackedGridRef;
use termfiles_terminal_protocol::Run;

use crate::vt::tracked_row;

/// What a mark says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunMark {
    Started,
    /// With the status, if the shell said it.
    Ended(Option<i32>),
}

/// What such a mark begins with.
const START: &[u8] = b"\x1b]133;";

/// The longest mark read. What else follows one, as `C;cmdline=...` does, says
/// nothing that is kept.
const LONGEST: usize = 16;

/// Finds the marks in the program's output, which arrives in pieces, cut
/// anywhere.
#[derive(Default)]
pub struct RunMarks {
    /// How much of [`START`] has been read.
    started: usize,
    /// What has been read after it.
    said: Vec<u8>,
}

impl RunMarks {
    /// Read up to the end of the next mark: how many bytes that is, and what
    /// the mark says. All of them when there is none.
    pub fn next(&mut self, bytes: &[u8]) -> (usize, Option<RunMark>) {
        let mut at = 0;
        while at < bytes.len() {
            // Nearly all output is none of this, skipped at once.
            if self.started == 0 {
                let Some(escape) = bytes[at..].iter().position(|&byte| byte == START[0]) else {
                    break;
                };
                at += escape;
            }
            let byte = bytes[at];
            at += 1;
            if self.started < START.len() {
                self.started = if byte == START[self.started] {
                    self.started + 1
                } else {
                    usize::from(byte == START[0])
                };
            } else if matches!(byte, 0x07 | 0x18 | 0x1a | 0x1b) {
                // ESC begins the `ESC \` that ends it, or another sequence.
                let mark = read_mark(&self.said);
                self.said.clear();
                self.started = usize::from(byte == START[0]);
                if mark.is_some() {
                    return (at, mark);
                }
            } else if self.said.len() < LONGEST {
                self.said.push(byte);
            }
        }
        (bytes.len(), None)
    }
}

/// What is between [`START`] and the end of a mark, if it is one of these.
fn read_mark(said: &[u8]) -> Option<RunMark> {
    let mut parts = said.split(|&byte| byte == b';');
    match parts.next()? {
        b"C" => Some(RunMark::Started),
        b"D" => {
            let status = parts.next().and_then(|part| std::str::from_utf8(part).ok());
            Some(RunMark::Ended(status.and_then(|part| part.parse().ok())))
        }
        _ => None,
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    /// The marks in `output`, each with how much of it was read by then: the
    /// same read whole and a byte at a time.
    fn marks(output: &str) -> Vec<(usize, RunMark)> {
        let read = |pieces: &mut dyn Iterator<Item = &[u8]>| {
            let (mut reader, mut read, mut found) = (RunMarks::default(), 0, Vec::new());
            for mut piece in pieces {
                while !piece.is_empty() {
                    let (length, mark) = reader.next(piece);
                    read += length;
                    found.extend(mark.map(|mark| (read, mark)));
                    piece = &piece[length..];
                }
            }
            found
        };
        let whole = read(&mut std::iter::once(output.as_bytes()));
        let cut = read(&mut output.as_bytes().chunks(1));
        assert_eq!(whole, cut, "{output:?}");
        whole
    }

    #[test]
    fn marks_are_found_where_they_end() {
        use RunMark::{Ended, Started};
        assert_eq!(marks("ls\r\n\x1b]133;C\x07out"), [(12, Started)]);
        assert_eq!(
            marks("\x1b]133;C\x07\x1b]133;D;130\x07"),
            [(8, Started), (20, Ended(Some(130)))]
        );
        assert_eq!(marks("\x1b\x1b]133;D\x1b\\"), [(9, Ended(None))]);
        assert_eq!(marks("\x1b]133;D;-2;aid=1\x07"), [(17, Ended(Some(-2)))]);
        let long = format!("\x1b]133;C;cmdline={}\x07", "x".repeat(99));
        assert_eq!(marks(&long), [(long.len(), Started)]);
    }

    #[test]
    fn nothing_else_is_a_mark() {
        for output in [
            "133;C\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07",
            "\x1b]1337;C\x07",
            "\x1b]133;C",
            "\x1b]0;133;C\x07",
        ] {
            assert_eq!(marks(output), [], "{output:?}");
        }
    }
}
