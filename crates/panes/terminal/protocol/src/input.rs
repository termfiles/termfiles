//! What the user does to a terminal, in the pane's own terms: the keys, and
//! the mouse over the grid.

/// The keys held with a key or the mouse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    /// The Super, Windows or Command key.
    pub platform: bool,
}

/// One key the platform reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keystroke {
    /// The key's name, as gpui names it: `a`, `enter`, `f5`, `up`.
    pub key: String,
    /// The character it types with what is held, if it types one.
    pub key_char: Option<String>,
    pub modifiers: Mods,
}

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

/// Where the pointer is, in the two forms a selection gesture wants: the cell
/// under it, and the pixel position within the grid (for half-cell rounding
/// and repeat-click distance).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerPos {
    pub col: u16,
    pub row: u16,
    pub x: f32,
    pub y: f32,
}

/// What happened to the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

/// Which button an event is about. The wheel is reported as presses of its
/// own buttons, one per notch, the way X11 numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
}

impl MouseButton {
    /// Whether this is one of the three buttons that can be held. The wheel
    /// "buttons" are only ever pressed.
    pub fn is_held_button(self) -> bool {
        matches!(self, Self::Left | Self::Middle | Self::Right)
    }
}

/// One mouse event, in the pane's own terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseInput {
    pub action: MouseAction,
    /// `None` for a motion with no button held.
    pub button: Option<MouseButton>,
    pub modifiers: Mods,
    /// The pointer, in the pane's whole-pixel cell grid.
    pub pos: PointerPos,
}
