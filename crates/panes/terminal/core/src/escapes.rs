//! Whether the program's output is between escape sequences.
//!
//! termfiles writes sequences of its own to the emulator (see
//! [`crate::trim`]), and one put in the middle of the program's would spoil
//! both. libghostty does not tell whether it is in the middle of one, so it
//! is followed here. Where this is wrong it has to be so by thinking a
//! sequence goes on, which only puts off what termfiles writes.

/// Follows the program's output.
#[derive(Default)]
pub struct Escapes {
    at: At,
}

/// What the output is in the middle of: it arrives in pieces, cut anywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum At {
    #[default]
    Text,
    /// After `ESC`, and any characters such as the `(` of `ESC ( B`.
    Escape,
    /// After `ESC [`.
    Control,
    /// In an operating system command (`ESC ]`), which BEL ends too.
    Command,
    /// In any other string (DCS, APC, PM or SOS).
    String,
}

impl Escapes {
    /// Whether what has been read ends outside any sequence.
    pub fn is_between(&self) -> bool {
        self.at == At::Text
    }

    /// Read more of the output.
    pub fn read(&mut self, mut bytes: &[u8]) {
        loop {
            // Nearly all output is text, skipped at once, and an image is
            // one long string.
            let skips = match self.at {
                At::Text => bytes.iter().position(|&byte| byte == 0x1b),
                At::Command | At::String => bytes
                    .iter()
                    .position(|byte| matches!(byte, 0x07 | 0x18 | 0x1a | 0x1b)),
                At::Escape | At::Control => Some(0),
            };
            let Some((&byte, rest)) = skips.and_then(|skips| bytes[skips..].split_first()) else {
                return;
            };
            self.at = match (self.at, byte) {
                (_, 0x1b) => At::Escape,
                // CAN and SUB cancel a sequence.
                (_, 0x18 | 0x1a) | (At::Command, 0x07) => At::Text,
                (At::Escape, b'[') => At::Control,
                (At::Escape, b']') => At::Command,
                (At::Escape, b'P' | b'_' | b'^' | b'X') => At::String,
                (At::Escape, 0x30..=0x7e) | (At::Control, 0x40..=0x7e) => At::Text,
                (at, _) => at,
            };
            bytes = rest;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `output` ends between sequences, read whole and a byte at a
    /// time.
    fn is_between(output: &str) -> bool {
        let mut whole = Escapes::default();
        whole.read(output.as_bytes());
        let mut cut = Escapes::default();
        for byte in output.bytes() {
            cut.read(&[byte]);
        }
        assert_eq!(whole.at, cut.at, "{output:?}");
        whole.is_between()
    }

    #[test]
    fn whole_sequences_end_in_text() {
        for output in [
            "",
            "plain\r\n",
            "\x1b[1;31mred\x1b[0m",
            "\x1b(B",
            "\x1b7",
            "\x1b]133;A\x07",
            "\x1b]8;;https://example.com\x1b\\",
            "\x1b_Gq=2;AAAA\x1b\\",
            "\x1bP+q544e\x1b\\",
            "\x1b[12\x18",
        ] {
            assert!(is_between(output), "{output:?}");
        }
    }

    #[test]
    fn unfinished_ones_do_not() {
        for output in [
            "\x1b",
            "\x1b[",
            "\x1b[1;3",
            // A line end inside a sequence does not end it.
            "\x1b[1\n",
            "\x1b(",
            "\x1b]0;title\n",
            "\x1b]0;title\x1b",
            "\x1b_Gq=2;AAAA\n",
            // BEL ends only an operating system command.
            "\x1bPdata\x07",
        ] {
            assert!(!is_between(output), "{output:?}");
        }
    }
}
