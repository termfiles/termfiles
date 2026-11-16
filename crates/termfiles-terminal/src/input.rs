//! Keystroke → bytes-for-the-child translation.
//!
//! GPUI reports a physical keystroke ([`Keystroke`]); the child process expects
//! whatever escape sequence the terminal protocol calls for, which depends on
//! terminal modes the child has set (application cursor keys, modifyOtherKeys,
//! the Kitty keyboard protocol, ...). libghostty's [`Encoder`] owns that
//! knowledge, so this module's whole job is to translate between the two
//! vocabularies — a mapping that is easy to get subtly wrong and therefore lives
//! in one place, with the mismatches it can't express collected at the bottom.

use gpui::{Keystroke, Modifiers as GpuiModifiers};
use libghostty_vt::Terminal;
use libghostty_vt::key::{Action, Encoder, Event, Key, Mods};

/// Which event a keystroke is.
///
/// The platform is the only thing that knows this: gpui reports a repeat as
/// another key-down with `is_held` set, and a release as a key-up event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    Press,
    /// The key was already down: the platform is repeating it while held.
    Repeat,
}

/// Owns the per-terminal key encoder.
///
/// `Encoder` and `Event` are `!Send` like the rest of libghostty, so this lives
/// beside [`crate::Vt`] on the UI thread.
pub struct KeyEncoder {
    encoder: Encoder<'static>,
    event: Event<'static>,
    /// Scratch buffer reused by [`KeyEncoder::encode`].
    bytes: Vec<u8>,
}

impl KeyEncoder {
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self {
            encoder: Encoder::new()?,
            event: Event::new()?,
            bytes: Vec::new(),
        })
    }

    /// Extra settings that are not derived from terminal state.
    ///
    /// `alt_esc_prefix` makes Alt+x send `ESC x`, which is what every shell
    /// expects; the alternative (the high-bit metacharacters used by some old
    /// terminals) is not worth supporting.
    pub fn configure(&mut self) -> &mut Self {
        self.encoder.set_alt_esc_prefix(true);
        self
    }

    /// Encode one keystroke against the terminal's current modes.
    ///
    /// Returns an empty slice when the keystroke produces no output (a bare
    /// modifier press, an unmapped key).
    pub fn encode(
        &mut self,
        terminal: &Terminal<'_, '_>,
        keystroke: &Keystroke,
        action: KeyAction,
    ) -> &[u8] {
        // Terminal modes change as the child runs, and they decide whether e.g.
        // an arrow key sends `ESC [ A` or `ESC O A`, so the encoder is refreshed
        // rather than configured once.
        self.encoder.set_options_from_terminal(terminal);

        self.bytes.clear();
        let Some(key) = key_from_name(&keystroke.key) else {
            return &[];
        };
        let text = text_for(keystroke, key);

        let action = match action {
            KeyAction::Press => Action::Press,
            KeyAction::Repeat => Action::Repeat,
        };

        self.event
            .set_action(action)
            .set_key(key)
            .set_mods(mods_from_gpui(&keystroke.modifiers))
            // Both codepoint fields carry the same value: the character the key
            // produces when nothing is held. It is what the Kitty keyboard
            // protocol reports as the key's identity, and the encoder cannot
            // otherwise tell which key produced the text — two keys can produce
            // the same character. With it unset, the encoder's entry lookup
            // fails and it sends the text through as plain bytes, which makes
            // Control chords arrive as their letter under the protocol.
            .set_unshifted_codepoint(unshifted_codepoint(keystroke, key, text))
            .set_utf8(text);

        self.encode_into_bytes();
        &self.bytes
    }

    /// Encode the release of a key that was pressed with [`KeyAction::Press`].
    ///
    /// Key releases exist only in the Kitty keyboard protocol's REPORT_EVENTS
    /// mode; the encoder emits nothing for them otherwise, so calling this is
    /// always safe. Whether a keystroke is a release is the platform's business
    /// — gpui reports it as a key-up event, where a repeat is another key-down
    /// with `is_held` set — so the action is stated here rather than derived.
    pub fn key_released(&mut self, terminal: &Terminal<'_, '_>, keystroke: &Keystroke) -> &[u8] {
        self.encoder.set_options_from_terminal(terminal);
        self.bytes.clear();
        let Some(key) = key_from_name(&keystroke.key) else {
            return &[];
        };
        let text = text_for(keystroke, key);
        self.event
            .set_action(Action::Release)
            .set_key(key)
            .set_mods(mods_from_gpui(&keystroke.modifiers))
            .set_unshifted_codepoint(unshifted_codepoint(keystroke, key, text))
            .set_utf8(text);
        self.encode_into_bytes();
        &self.bytes
    }

    /// Encode into [`KeyEncoder::bytes`], working around the library's own
    /// buffer growth.
    ///
    /// `Encoder::encode_to_vec` is supposed to grow its buffer and retry when
    /// the sequence does not fit, but its arithmetic is off: it reserves
    /// `required - remaining` bytes on a buffer that is `remaining` bytes short,
    /// so any sequence longer than the initial 8 bytes fails every time,
    /// silently — the caller only sees an `OutOfSpace` it cannot act on. Retrying
    /// with the buffer sized to what the error asked for lands in the same trap.
    /// Encoding into a slice this module owns, where the required length comes
    /// back as a plain number, avoids it.
    fn encode_into_bytes(&mut self) {
        self.bytes.clear();

        let mut spare = 64;
        loop {
            let mut buf = vec![0u8; spare];
            match self.encoder.encode(&self.event, &mut buf) {
                Ok(len) => {
                    self.bytes.extend_from_slice(&buf[..len]);
                    return;
                }
                Err(err) => match err {
                    libghostty_vt::Error::OutOfSpace { required } => {
                        spare = required.max(spare * 2)
                    }
                    other => {
                        log::warn!("failed to encode a key event: {other}");
                        return;
                    }
                },
            }
        }
    }
}

/// The literal text a keystroke produces, or `None` when it produces none.
///
/// A control or command chord is a command, not text: sending `"c"` alongside
/// `CTRL` would make libghostty emit `c` instead of the `0x03` the combination
/// means.
fn text_for(keystroke: &Keystroke, _key: Key) -> Option<&str> {
    let mods = &keystroke.modifiers;
    if mods.control || mods.alt || mods.platform {
        return None;
    }
    keystroke.key_char.as_deref()
}

/// The character a key produces when nothing is held.
///
/// It is the same character for every keyboard layout, which is why the encoder
/// wants it instead of the layout-resolved text: it identifies the key, not what
/// this user's layout currently maps onto it.
///
/// The text only tells us that character while Shift is the only modifier. Shift
/// changes the character (`a` → `A`) while every other combination is a command
/// whose text, when there is any, is already the unshifted character — so the
/// text can be used directly there. Otherwise the key's own name is the source:
/// a shifted punctuation key is named by the unshifted character on it (GPUI
/// reports `2` with `SHIFT` for `@`), and a non-ASCII key (`あ` with Shift) has
/// no codepoint of its own, where the text is the only thing that does.
fn unshifted_codepoint(keystroke: &Keystroke, key: Key, text: Option<&str>) -> char {
    let mods = &keystroke.modifiers;
    let text_char = text.and_then(|text| {
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => Some(ch),
            // Text carrying a modifier sequence describes no single key.
            _ => None,
        }
    });

    // A control, super, or alt chord is not the key's identity: GPUI reports a
    // Ctrl chord against the key's base character, so its text (when present)
    // already is the unshifted character.
    if mods.control || mods.alt || mods.platform {
        if let Some(ch) = text_char {
            return ch;
        }
    }

    // The key's name, which is the unshifted character for printable keys.
    let mut name_chars = keystroke.key.chars();
    if let (Some(ch), None) = (name_chars.next(), name_chars.next()) {
        if !ch.is_ascii_graphic() {
            return ch;
        }
        if mods.shift {
            return ch.to_ascii_lowercase();
        }
        if let Some(ch) = text_char {
            return ch;
        }
        return ch;
    }

    // A named key (`space`, an arrow, a function key) only has its text, if
    // anything.
    text_char.or_else(|| key_codepoint(key)).unwrap_or('\0')
}

/// The character for keys whose name does not spell one.
fn key_codepoint(key: Key) -> Option<char> {
    match key {
        Key::Space => Some(' '),
        Key::Enter => Some('\r'),
        Key::Tab => Some('\t'),
        _ => None,
    }
}

pub(crate) fn mods_from_gpui(modifiers: &GpuiModifiers) -> Mods {
    let mut mods = Mods::empty();
    mods.set(Mods::SHIFT, modifiers.shift);
    mods.set(Mods::CTRL, modifiers.control);
    mods.set(Mods::ALT, modifiers.alt);
    mods.set(Mods::SUPER, modifiers.platform);
    mods
}

/// Map a GPUI key name to libghostty's key code.
///
/// GPUI's vocabulary for named keys (`up`, `pageup`, `escape`, ...) is large and
/// stable; this covers all of it plus the printable ASCII range. A single
/// character that has no physical key is still returned as [`Key::Unidentified`]
/// rather than dropped: the encoder derives its output from the UTF-8 text, so
/// dropping the keystroke here would lose the character. The characters with no
/// key of their own are exactly the ones a layout puts on shifted or
/// layout-specific keys (`!`, `{`, `_`, `｜`, ...).
fn key_from_name(name: &str) -> Option<Key> {
    // Single characters: `a`-`z`, `0`-`9`, punctuation, and whatever else a
    // layout can type. Compared by `char`, not by byte length, so a multi-byte
    // character is not silently treated as a named key.
    let mut chars = name.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        return Some(key_from_char(ch).unwrap_or(Key::Unidentified));
    }

    let key = match name {
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "insert" => Key::Insert,
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "escape" => Key::Escape,
        "space" => Key::Space,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "up" => Key::ArrowUp,
        "down" => Key::ArrowDown,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "back" => Key::Unidentified,
        "forward" => Key::Unidentified,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        // Shift-Tab arrives as an ISO_Left_Tab keysym, which GPUI reports as
        // plain "tab" with SHIFT set, so no special case is needed here.
        _ => return None,
    };
    Some(key)
}

fn key_from_char(ch: char) -> Option<Key> {
    let key = match ch {
        'a' => Key::A,
        'b' => Key::B,
        'c' => Key::C,
        'd' => Key::D,
        'e' => Key::E,
        'f' => Key::F,
        'g' => Key::G,
        'h' => Key::H,
        'i' => Key::I,
        'j' => Key::J,
        'k' => Key::K,
        'l' => Key::L,
        'm' => Key::M,
        'n' => Key::N,
        'o' => Key::O,
        'p' => Key::P,
        'q' => Key::Q,
        'r' => Key::R,
        's' => Key::S,
        't' => Key::T,
        'u' => Key::U,
        'v' => Key::V,
        'w' => Key::W,
        'x' => Key::X,
        'y' => Key::Y,
        'z' => Key::Z,
        '0' => Key::Digit0,
        '1' => Key::Digit1,
        '2' => Key::Digit2,
        '3' => Key::Digit3,
        '4' => Key::Digit4,
        '5' => Key::Digit5,
        '6' => Key::Digit6,
        '7' => Key::Digit7,
        '8' => Key::Digit8,
        '9' => Key::Digit9,
        '-' => Key::Minus,
        '=' => Key::Equal,
        '[' => Key::BracketLeft,
        ']' => Key::BracketRight,
        '\\' => Key::Backslash,
        ';' => Key::Semicolon,
        '\'' => Key::Quote,
        ',' => Key::Comma,
        '.' => Key::Period,
        '/' => Key::Slash,
        '`' => Key::Backquote,
        _ => return None,
    };
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_digits_map() {
        assert_eq!(key_from_name("a"), Some(Key::A));
        assert_eq!(key_from_name("7"), Some(Key::Digit7));
        assert_eq!(key_from_name("space"), Some(Key::Space));
        assert_eq!(key_from_name("up"), Some(Key::ArrowUp));
    }

    #[test]
    fn unknown_keys_are_reported() {
        assert_eq!(key_from_name("menu"), None);
        assert_eq!(key_from_name("capslock"), None);
    }

    #[test]
    fn every_single_character_has_a_key() {
        // A character with no physical key of its own must still reach the
        // encoder as `Unidentified`, because the encoder derives its output from
        // the UTF-8 text. Returning `None` here is what dropped `!`, `{`, `_` …
        for ch in "!@#$%^&*()_+{}|:\"<>?~あé".chars() {
            let name = ch.to_string();
            assert!(key_from_name(&name).is_some(), "{ch:?} was dropped");
        }
        // None of these have a key of their own; the layout decides which
        // physical key produces them, so the text is the only correct input.
        assert_eq!(key_from_name("!"), Some(Key::Unidentified));
        assert_eq!(key_from_name("{"), Some(Key::Unidentified));
        assert_eq!(key_from_name("("), Some(Key::Unidentified));
        assert_eq!(key_from_name("|"), Some(Key::Unidentified));
        assert_eq!(key_from_name("あ"), Some(Key::Unidentified));
        // Ones that ARE a key of their own keep their code.
        assert_eq!(key_from_name("-"), Some(Key::Minus));
        assert_eq!(key_from_name("["), Some(Key::BracketLeft));
        assert_eq!(key_from_name("1"), Some(Key::Digit1));
    }
}
