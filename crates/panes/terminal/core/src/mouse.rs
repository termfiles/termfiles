//! Reporting the mouse to a child that asked for it.
//!
//! Programs such as vim, htop, less and tmux turn on a mouse tracking mode
//! (`CSI ? 1000 h` and its relatives) and then expect clicks, drags and the
//! wheel as escape sequences on their input. Ghostty's encoder does the
//! protocol work — which events the active mode reports, and in which format
//! (X10, UTF-8, SGR, urxvt, SGR-pixels) — read from the terminal's own state,
//! so this only has to describe the event.

use libghostty_vt::Terminal;
use libghostty_vt::error::Result as VtResult;
use libghostty_vt::mouse::{
    Action as VtAction, Button as VtButton, Encoder, EncoderSize, Event, Position,
};

use termfiles_terminal_protocol::{MouseAction, MouseButton, MouseInput, Size};

use crate::input::mods_from;

/// The button as Ghostty numbers it.
fn to_vt(button: MouseButton) -> VtButton {
    match button {
        MouseButton::Left => VtButton::Left,
        MouseButton::Middle => VtButton::Middle,
        MouseButton::Right => VtButton::Right,
        MouseButton::WheelUp => VtButton::Four,
        MouseButton::WheelDown => VtButton::Five,
        MouseButton::WheelLeft => VtButton::Six,
        MouseButton::WheelRight => VtButton::Seven,
    }
}

/// Ghostty's encoder, the reusable event fed to it, and which buttons are
/// down — the encoder needs that last fact to tell a drag from a plain move
/// in button-event mode (1002), and nothing else remembers it.
pub(crate) struct MouseReporter {
    encoder: Encoder<'static>,
    event: Event<'static>,
    held: u8,
    /// The cell (and held button) of the last motion that went out.
    ///
    /// A move inside the same cell is not news to a program that thinks in
    /// cells, and sending one per pixel would flood the child. Kept here
    /// rather than left to the encoder's own last-cell tracking, which forgets
    /// the cell whenever its options are set — and they are set on every
    /// event, since the child can change modes at any time.
    last_motion: Option<(u16, u16, Option<MouseButton>)>,
}

impl MouseReporter {
    pub(crate) fn new() -> VtResult<Self> {
        Ok(Self {
            encoder: Encoder::new()?,
            event: Event::new()?,
            held: 0,
            last_motion: None,
        })
    }

    /// The bytes `input` should put on the wire, given the terminal's current
    /// tracking mode and format. Empty when the mode does not report it.
    pub(crate) fn encode(
        &mut self,
        terminal: &Terminal<'_, '_>,
        input: MouseInput,
        size: Size,
    ) -> Vec<u8> {
        if let Some(button) = input.button.filter(|button| button.is_held_button()) {
            let bit = 1 << (button as u8);
            match input.action {
                MouseAction::Press => self.held |= bit,
                MouseAction::Release => self.held &= !bit,
                MouseAction::Motion => {}
            }
        }

        // A press or release resets it, so the first move after one is always
        // reported, even inside the same cell.
        let cell = match input.action {
            MouseAction::Motion => {
                let cell = Some((input.pos.col, input.pos.row, input.button));
                if cell == self.last_motion {
                    return Vec::new();
                }
                cell
            }
            MouseAction::Press | MouseAction::Release => None,
        };

        let cell_width = u32::from(size.cell_width.max(1));
        let cell_height = u32::from(size.cell_height.max(1));
        self.encoder
            .set_options_from_terminal(terminal)
            .set_size(EncoderSize {
                screen_width: u32::from(size.cols) * cell_width,
                screen_height: u32::from(size.rows) * cell_height,
                cell_width,
                cell_height,
                padding_top: 0,
                padding_bottom: 0,
                padding_right: 0,
                padding_left: 0,
            })
            .set_any_button_pressed(self.held != 0);

        self.event
            .set_action(match input.action {
                MouseAction::Press => VtAction::Press,
                MouseAction::Release => VtAction::Release,
                MouseAction::Motion => VtAction::Motion,
            })
            .set_button(input.button.map(to_vt))
            .set_mods(mods_from(&input.modifiers))
            .set_position(Position {
                x: input.pos.x,
                y: input.pos.y,
            });

        let mut bytes = Vec::new();
        if let Err(err) = self.encoder.encode_to_vec(&self.event, &mut bytes) {
            log::warn!("failed to encode a mouse event: {err}");
            bytes.clear();
        }
        // Only a motion that was actually sent counts as the last one: a move
        // the mode ignored has told the child nothing.
        if !bytes.is_empty() {
            self.last_motion = cell;
        }
        bytes
    }
}
