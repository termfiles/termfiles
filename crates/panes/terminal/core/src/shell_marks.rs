//! The marks the shell makes in its output (OSC 133): where a prompt starts and
//! what is typed at it, and when a command starts and ends.
//!
//! The emulator keeps on each row whether it is a prompt's, but neither tells of
//! the marks nor keeps the rest, so they are looked for in the output on its way
//! there.

/// What a mark says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellMark {
    /// A prompt starts here: `A`.
    Prompt,
    /// What is typed at it starts here: `B`.
    Input,
    /// A command started: `C`.
    Started,
    /// It ended, with the status if the shell said it: `D;<status>`.
    Ended(Option<i32>),
}

/// What such a mark begins with.
const START: &[u8] = b"\x1b]133;";

/// How much of a mark is read. What follows in a longer one, as
/// `C;cmdline=...`, says nothing that is kept.
const LONGEST: usize = 64;

/// Finds the marks in the program's output, which arrives in pieces, cut
/// anywhere.
#[derive(Default)]
pub struct ShellMarks {
    /// How much of [`START`] has been read.
    started: usize,
    /// What has been read after it.
    said: Vec<u8>,
}

impl ShellMarks {
    /// Read up to the end of the next mark: how many bytes that is, and what
    /// the mark says. All of them when there is none.
    pub fn next(&mut self, bytes: &[u8]) -> (usize, Option<ShellMark>) {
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
fn read_mark(said: &[u8]) -> Option<ShellMark> {
    let mut parts = said.split(|&byte| byte == b';');
    match parts.next()? {
        b"A" => {
            // One of another kind goes on with a prompt: at its right side, or on a
            // further line typed.
            let is_first = parts.all(|part| !part.starts_with(b"k=") || part == b"k=i");
            is_first.then_some(ShellMark::Prompt)
        }
        b"B" => Some(ShellMark::Input),
        b"C" => Some(ShellMark::Started),
        b"D" => {
            let status = parts.next().and_then(|part| std::str::from_utf8(part).ok());
            Some(ShellMark::Ended(status.and_then(|part| part.parse().ok())))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The marks in `output`, each with how much of it was read by then: the
    /// same read whole and a byte at a time.
    fn marks(output: &str) -> Vec<(usize, ShellMark)> {
        let read = |pieces: &mut dyn Iterator<Item = &[u8]>| {
            let (mut reader, mut read, mut found) = (ShellMarks::default(), 0, Vec::new());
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
        use ShellMark::{Ended, Input, Prompt, Started};
        assert_eq!(marks("ls\r\n\x1b]133;C\x07out"), [(12, Started)]);
        assert_eq!(
            marks("\x1b]133;C\x07\x1b]133;D;130\x07"),
            [(8, Started), (20, Ended(Some(130)))]
        );
        assert_eq!(marks("\x1b\x1b]133;D\x1b\\"), [(9, Ended(None))]);
        assert_eq!(marks("\x1b]133;D;-2;aid=1\x07"), [(17, Ended(Some(-2)))]);
        let long = format!("\x1b]133;C;cmdline={}\x07", "x".repeat(99));
        assert_eq!(marks(&long), [(long.len(), Started)]);
        assert_eq!(
            marks("\x1b]133;A;k=i;redraw=0\x07$ \x1b]133;B\x07"),
            [(21, Prompt), (31, Input)]
        );
        assert_eq!(marks("\x1b]133;A\x07"), [(8, Prompt)]);
    }

    #[test]
    fn nothing_else_is_a_mark() {
        for output in [
            "133;C\x07",
            "\x1b]133;P;k=r\x07right",
            "\x1b]133;A;cl=m;k=s\x07",
            "\x1b]1337;C\x07",
            "\x1b]133;C",
            "\x1b]0;133;C\x07",
        ] {
            assert_eq!(marks(output), [], "{output:?}");
        }
    }
}
