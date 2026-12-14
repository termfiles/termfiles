//! Whether the program has asked for a cursor that blinks.
//!
//! libghostty tells only its mode 12 (`CSI ? 12 h` and `l`), which DECSCUSR
//! (`CSI Ps SP q`) sets too, so what it tells cannot be used here: mode 12 is
//! not followed. Programs turn it off without meaning to, showing the cursor
//! again as terminfo says to (`cnorm` of `xterm-256color`), and a cursor set
//! to blink would stop for good after the first of them. So what is followed,
//! DECSCUSR and a reset (`ESC c`), is picked out of the output here.

/// Reads the program's output for what it says of the cursor blinking.
#[derive(Default)]
pub struct CursorBlink {
    /// What the program asked for; `None` for the default.
    asked: Option<bool>,
    at: At,
}

/// How far into a sequence that matters the output has come: it arrives in
/// pieces, cut anywhere.
#[derive(Clone, Copy, Default)]
enum At {
    #[default]
    Text,
    /// After `ESC`.
    Escape,
    /// After `ESC [`, and the digits of its one number so far.
    Number(u16),
    /// After the space that follows the number.
    Space(u16),
}

impl CursorBlink {
    /// Whether the cursor blinks, with `default` what it does unasked.
    pub fn is_on(&self, default: bool) -> bool {
        self.asked.unwrap_or(default)
    }

    /// Read more of the output; whether what is asked for changed.
    pub fn read(&mut self, mut bytes: &[u8]) -> bool {
        let before = self.asked;
        loop {
            if let At::Text = self.at {
                // Nearly all output is text, skipped at once.
                let Some(escape) = bytes.iter().position(|&byte| byte == 0x1b) else {
                    break;
                };
                bytes = &bytes[escape..];
            }
            let Some((&byte, rest)) = bytes.split_first() else {
                break;
            };
            self.step(byte);
            bytes = rest;
        }
        self.asked != before
    }

    fn step(&mut self, byte: u8) {
        self.at = match (self.at, byte) {
            (_, 0x1b) => At::Escape,
            // Other control characters act without ending a sequence, but
            // for the two that cancel it (CAN and SUB).
            (at, 0..0x20) if !matches!(byte, 0x18 | 0x1a) => at,
            (At::Escape, b'[') => At::Number(0),
            (At::Escape, b'c') => {
                self.asked = None;
                At::Text
            }
            (At::Number(number), b'0'..=b'9') => At::Number(
                number
                    .saturating_mul(10)
                    .saturating_add(u16::from(byte - b'0')),
            ),
            (At::Number(number), b' ') => At::Space(number),
            (At::Space(number), b'q') => {
                match number {
                    0 => self.asked = None,
                    1 | 3 | 5 => self.asked = Some(true),
                    2 | 4 | 6 => self.asked = Some(false),
                    _ => {}
                }
                At::Text
            }
            _ => At::Text,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is asked for after `output`, whole and a byte at a time.
    fn asked(output: &str) -> Option<bool> {
        let mut whole = CursorBlink::default();
        whole.read(output.as_bytes());
        let mut cut = CursorBlink::default();
        for byte in output.bytes() {
            cut.read(&[byte]);
        }
        assert_eq!(whole.asked, cut.asked, "{output:?}");
        whole.asked
    }

    #[test]
    fn the_last_one_asked_for_holds() {
        assert_eq!(asked("plain"), None);
        assert_eq!(asked("a\x1b[5 qb"), Some(true));
        assert_eq!(asked("\x1b[5 q\x1b[2 q"), Some(false));
        assert_eq!(asked("\x1b[5 q\x1b[0 q"), None);
        assert_eq!(asked("\x1b[5 q\x1b[ q"), None);
        assert_eq!(asked("\x1b[5 q\x1bc"), None);
    }

    #[test]
    fn nothing_else_is_taken_for_it() {
        for other in [
            "\x1b[?12l",
            "\x1b[?5 q",
            "\x1b[2q",
            "\x1b[9 q",
            "\x1b[1;2 q",
            "\x1b(c",
            "c",
            "[2 q",
            "\x1b[2\x18 q",
            "\x1b[65538 q",
        ] {
            assert_eq!(asked(&format!("\x1b[5 q{other}")), Some(true), "{other:?}");
        }
    }

    #[test]
    fn a_sequence_begun_again_counts() {
        assert_eq!(asked("\x1b[1\x1b[2 q"), Some(false));
        assert_eq!(asked("\x1b[\r2 q"), Some(false), "a control inside it");
    }
}
