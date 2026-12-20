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
use std::time::{Duration, Instant};

use anyhow::Result;
use gpui::{App, AppContext as _, BackgroundExecutor, Entity};
use termfiles_terminal_core::Terminal;

pub use termfiles_terminal_protocol::{
    Attrs, Cell, Command, Cursor, CursorShape, HYPERLINK_SCHEMES, Hyperlink, HyperlinkSpan, Image,
    KeyAction, Keystroke, Mods, MouseAction, MouseButton, MouseInput, PixelFormat, Placement,
    PointerPos, Reply, Rgb8, Screen, SelectedSpan, SharedScreen, Size, State, Update,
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

/// How long output is taken in before the UI thread is left to the rest of
/// the window for [`REST`]: less than a frame, so that none is missed.
const WORK: Duration = Duration::from_millis(8);

/// How long the UI thread is left to the rest of the window after [`WORK`].
///
/// The output is taken in on the UI thread, and a program that never stops
/// writing (`yes`) always has more of it waiting: taken in without a rest,
/// it would keep the thread from ever drawing, or hearing a Ctrl+C.
const REST: Duration = Duration::from_millis(2);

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
        let mut alive = true;
        let executor = cx.background_executor().clone();
        each_with_rest(&output, &executor, |chunk| {
            let Some(core) = core.upgrade() else {
                alive = false;
                return false;
            };
            let update = {
                let start = Instant::now();
                let mut core = core.borrow_mut();
                core.feed_chunk(&chunk);
                core.pump_bounded(MAX_CHUNKS_PER_FRAME, WORK.saturating_sub(start.elapsed()));
                Update {
                    output: true,
                    ..core.update()
                }
            };
            // The last of it is taken in, and the end told, below.
            if !update.state.running {
                return false;
            }
            alive = ui.update(cx, |pane, cx| pane.apply(update, cx)).is_ok();
            alive
        })
        .await;
        if !alive {
            return;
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

/// Give `take` each chunk of `output` as it comes, resting for [`REST`] after
/// each [`WORK`], until the output ends or `take` says to stop.
async fn each_with_rest<Chunk>(
    output: &flume::Receiver<Chunk>,
    executor: &BackgroundExecutor,
    mut take: impl FnMut(Chunk) -> bool,
) {
    let mut since = Instant::now();
    while let Ok(chunk) = output.recv_async().await {
        if !take(chunk) {
            return;
        }
        // Time spent waiting counts too, which costs an idle shell's first
        // output nothing, and the one after it a rest at most.
        if since.elapsed() >= WORK {
            executor.timer(REST).await;
            since = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A program that always has more to say leaves the thread to others
    /// once it has been taken in for a while.
    #[gpui::test]
    async fn endless_output_leaves_the_thread_to_others(cx: &mut gpui::TestAppContext) {
        let (more, output) = flume::bounded(1);
        more.send(()).unwrap();
        let taken = Rc::new(Cell::new(0));
        let count = taken.clone();
        let _task = cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            each_with_rest(&output, &executor, |chunk| {
                count.set(count.get() + 1);
                // Were there no rest, this would go on for ever.
                assert!(count.get() < 100, "no rest");
                std::thread::sleep(WORK);
                more.send(chunk).is_ok()
            })
            .await;
        });
        cx.run_until_parked();
        assert_eq!(taken.get(), 1);
        cx.executor().advance_clock(REST);
        cx.run_until_parked();
        assert_eq!(taken.get(), 2);
    }
}
