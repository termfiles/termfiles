//! A terminal pane, its core and its UI made and connected (see AGENTS.md,
//! "How the crates are split").
//!
//! This supplies the process, the placement, and the pixels; the emulator
//! is Ghostty's, via `libghostty_vt`, in the core. Nothing here knows of the
//! application.
//!
//! ```no_run
//! use termfiles_terminal::{CellMetrics, TerminalElement, TerminalStyle, new_terminal};
//! # fn example(cx: &mut gpui::App) -> anyhow::Result<()> {
//! let style = TerminalStyle::default();
//! let metrics = CellMetrics::measure(&style, cx.text_system());
//! let pane = new_terminal("bash", &[], None, &[], Default::default(), cx)?;
//! let screen = pane.read(cx).screen();
//! let element = TerminalElement::new(screen, style, metrics);
//! # let _ = element;
//! # Ok(())
//! # }
//! ```

use std::cell::RefCell;
use std::ffi::OsStr;
use std::path::Path;
use std::rc::Rc;

use anyhow::Result;
use gpui::{App, AppContext as _, Entity};
use termfiles_terminal_core::Terminal;

pub use termfiles_terminal_protocol::{
    Attrs, Cell, Command, Cursor, Image, KeyAction, Keystroke, Mods, MouseAction, MouseButton,
    MouseInput, PixelFormat, Placement, PointerPos, Reply, Rgb8, Screen, SharedScreen, Size, State,
    Update,
};
pub use termfiles_terminal_ui::{
    CellMetrics, Exited, OutputTaken, TerminalElement, TerminalPane, TerminalStyle, handle_ime,
    keystroke_from, mods_from,
};

/// How much output one frame may consume from a busy shell.
///
/// Bounded because the painter, not the parser, is what costs: draining the
/// whole channel before each paint lets a fast producer make the amount to draw
/// grow with the backlog, so the screen falls further behind with every frame.
const MAX_CHUNKS_PER_FRAME: usize = 64;

/// A new terminal sized per `size`, running `program` with `args` in `cwd`,
/// `env` added to its environment.
///
/// The UI hands its commands to the core directly. What the child writes
/// is taken in here once the UI sends `Command::StartReading`, and the UI
/// is told after each frame's worth; when the output ends, the last of it
/// is taken in and the UI told so (`Exited`). Nothing waits on the output
/// before that, as a test's scheduler refuses a wakeup from the pty's
/// reader thread.
pub fn new_terminal(
    program: &str,
    args: &[String],
    cwd: Option<&Path>,
    env: &[(&str, &OsStr)],
    size: Size,
    cx: &mut App,
) -> Result<Entity<TerminalPane>> {
    let core = Rc::new(RefCell::new(Terminal::with_env(
        program, args, cwd, env, size,
    )?));
    let (screen, state) = {
        let core = core.borrow();
        (core.screen(), core.state())
    };
    let (start, started) = flume::bounded::<()>(1);
    let send = {
        let core = core.clone();
        Rc::new(move |command: Command| {
            let starts = command == Command::StartReading;
            let update = core.borrow_mut().handle(command);
            if starts {
                let _ = start.try_send(());
            }
            update
        })
    };
    let pane = cx.new(|_| TerminalPane::new(screen, state, send));
    let (core, ui) = (Rc::downgrade(&core), pane.downgrade());
    let reading = cx.spawn(async move |cx| {
        if started.recv_async().await.is_err() {
            return;
        }
        let Some(output) = core.upgrade().and_then(|core| core.borrow().output()) else {
            return;
        };
        // The child's end is told by `running`, not by the channel: the
        // reader thread's sender lives inside the pty, so the channel stays
        // connected after the child exits.
        while let Ok(chunk) = output.recv_async().await {
            let Some(core) = core.upgrade() else { return };
            let update = {
                let mut core = core.borrow_mut();
                core.feed(&chunk);
                core.pump_bounded(MAX_CHUNKS_PER_FRAME);
                Update {
                    output: true,
                    ..core.update()
                }
            };
            // The last of it is taken in, and the end told, below.
            if !update.state.running {
                break;
            }
            if ui.update(cx, |pane, cx| pane.apply(update, cx)).is_err() {
                return;
            }
        }
        // Take in and show what the child left.
        let Some(core) = core.upgrade() else { return };
        let update = {
            let mut core = core.borrow_mut();
            core.pump();
            Update {
                output: true,
                ..core.update()
            }
        };
        let _ = ui.update(cx, |pane, cx| pane.apply(update, cx));
    });
    pane.update(cx, |pane, _| pane.keep_reading(reading));
    Ok(pane)
}
