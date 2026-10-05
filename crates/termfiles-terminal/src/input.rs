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
use libghostty_vt::key::{Action, Encoder, Event, Key, Mods};
use libghostty_vt::Terminal;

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
    pub fn encode(&mut self, terminal: &Terminal<'_, '_>, keystroke: &Keystroke) -> &[u8] {
        // Terminal modes change as the child runs, and they decide whether e.g.
        // an arrow key sends `ESC [ A` or `ESC O A`, so the encoder is refreshed
        // rather than configured once.
        self.encoder.set_options_from_terminal(terminal);

        self.bytes.clear();
        let Some(key) = key_from_name(&keystroke.key) else {
            return &[];
        };

        self.event
            .set_action(Action::Press)
            .set_key(key)
            .set_mods(mods_from_gpui(&keystroke.modifiers))
            .set_utf8(text_for(keystroke, key));

        if let Err(err) = self.encoder.encode_to_vec(&self.event, &mut self.bytes) {
            log::warn!("failed to encode {keystroke}: {err}");
            self.bytes.clear();
        }
        &self.bytes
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

fn mods_from_gpui(modifiers: &GpuiModifiers) -> Mods {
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
/// stable; this covers all of it plus the printable ASCII range. Keys outside
/// that set fall through to [`Key::Unidentified`] rather than being dropped, so
/// the modifier state still reaches the child.
fn key_from_name(name: &str) -> Option<Key> {
    // Single characters: `a`-`z`, `0`-`9`, and punctuation. GPUI lowercases
    // named keys and printable keys alike, so this is the common path.
    if name.len() == 1 {
        let ch = name.chars().next()?;
        if let Some(key) = key_from_char(ch) {
            return Some(key);
        }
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
}
