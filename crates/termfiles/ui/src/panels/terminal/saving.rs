//! Saving an output as it is printed: once `file_ops::output` has made the
//! file, what the core tells of the output is written to it every so often,
//! until the command ends, or the user stops it.
//!
//! The file is written off the UI thread, one piece after another. While one
//! is being written no more is asked of the core, which keeps it.

use termfiles_protocol::work::OutputLines;
use termfiles_terminal_protocol::Printed;

use super::*;
use crate::actions::terminal::StopSavingOutput;

/// How often what was printed since is written.
const EVERY: Duration = Duration::from_millis(500);

/// An output followed in a terminal, to be saved.
///
/// Dropped, it is followed no more. It keeps the terminal, whose pane may be
/// closed, or be given another shell, before it is saved.
pub struct FollowedOutput {
    terminal: Entity<TerminalPane>,
    id: u64,
    /// Whether its command had ended already as it was asked for.
    pub ended: bool,
}

impl FollowedOutput {
    /// Follow the output at this row of the view, or with `None` the last one.
    fn new(terminal: &Entity<TerminalPane>, row: Option<u16>, cx: &App) -> Option<Self> {
        let followed = terminal.read(cx).follow(row)?;
        Some(Self {
            terminal: terminal.clone(),
            id: followed.id,
            ended: followed.ended,
        })
    }

    /// What it has printed since this was last asked.
    pub fn take(&self, cx: &App) -> Printed {
        let printed = self.terminal.read(cx).take_printed(self.id);
        printed.unwrap_or_else(|| Printed {
            ended: true,
            ..Printed::default()
        })
    }

    /// Follow it no more.
    pub fn leave(self, cx: &App) {
        self.terminal.read(cx).unfollow(self.id);
    }
}

/// An output being saved.
pub struct Saving {
    output: FollowedOutput,
    /// To what writes the file, which ends once this is dropped.
    lines: flume::Sender<OutputLines>,
    /// What the file ends with that may still change.
    rest: String,
    /// Set if it ends before the command does.
    stopped: Rc<Cell<bool>>,
}

impl Saving {
    /// Have what was printed since written; whether that was all of it.
    fn write(&mut self, cx: &App) -> bool {
        let Printed {
            settled,
            rest,
            ended,
        } = self.output.take(cx);
        if !settled.is_empty() || rest != self.rest {
            self.rest.clone_from(&rest);
            // Once writing has failed nothing takes it, and that is told.
            let _ = self.lines.send(OutputLines { settled, rest });
        }
        ended
    }

    /// Write what there is, and no more.
    fn stop(mut self, cx: &App) {
        let ended = self.write(cx);
        self.stopped.set(!ended);
        self.output.leave(cx);
    }
}

impl TerminalPanel {
    /// Follow the output at this row of the view, or with `None` the last one,
    /// to be saved.
    pub(super) fn follow_output(&self, row: Option<u16>, cx: &App) -> Option<FollowedOutput> {
        FollowedOutput::new(&self.pane, row, cx)
    }

    /// Whether an output is being saved here.
    pub fn is_saving(&self) -> bool {
        !self.savings.is_empty()
    }

    /// Whether the output at this row of the view is being saved.
    pub(super) fn is_saved_at(&self, row: u16, cx: &App) -> bool {
        self.is_saving() && self.pane.read(cx).is_followed(row)
    }

    /// Go on saving `output` to the file at `path`, which ends with `rest`
    /// after `settled` bytes that stay as they are.
    pub fn save_as_printed(
        &mut self,
        output: FollowedOutput,
        path: PathBuf,
        settled: u64,
        rest: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let shown = crate::panels::file_log::shown(&path, cx);
        let core = Core::get(cx);
        let opened = core.ask(|answer| work::Command::OpenOutput {
            path,
            settled,
            answer,
        });
        let file = opened.inspect_err(|_| self.pane.read(cx).unfollow(output.id))?;

        let (lines, to_write) = flume::unbounded();
        let (written, outcome) = flume::bounded(1);
        let write_all = async move {
            let mut outcome = Ok(());
            while outcome.is_ok()
                && let Ok(lines) = to_write.recv_async().await
            {
                outcome = core.ask(|answer| work::Command::WriteOutput {
                    file,
                    lines,
                    answer,
                });
            }
            core.tell(work::Command::CloseOutput(file));
            let _ = written.send(outcome);
        };
        // Not kept with the panel, as neither of these is: closing the pane
        // leaves the last of it to be written.
        cx.background_executor().spawn(write_all).detach();
        let (id, stopped) = (output.id, Rc::new(Cell::new(false)));
        let workspace = self.workspace.clone();
        cx.spawn({
            let stopped = stopped.clone();
            async move |this, cx| {
                let Ok(outcome) = outcome.recv_async().await else {
                    return;
                };
                let said = match outcome {
                    Err(why) => Err(format!("Stopped saving the output to {shown}: {why}")),
                    Ok(()) if stopped.get() => Ok(format!("Stopped saving the output to {shown}")),
                    Ok(()) => Ok(format!("Saved the output to {shown}")),
                };
                let _ = this.update(cx, |panel, cx| panel.forget_saving(id, cx));
                let _ = workspace.update(cx, |workspace, cx| workspace.show_notice(said, cx));
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let goes_on = this.update(cx, |panel, cx| panel.write_printed(id, cx));
                if !goes_on.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        self.savings.push(Saving {
            output,
            lines,
            rest,
            stopped,
        });
        cx.notify();
        Ok(())
    }

    /// Have what an output has printed since written, unless the last of it
    /// still is. Whether there is more to come.
    fn write_printed(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let saving = self.savings.iter_mut().find(|it| it.output.id == id);
        let Some(saving) = saving else {
            return false;
        };
        if !saving.lines.is_empty() {
            return true;
        }
        let ended = saving.write(cx);
        if ended {
            self.forget_saving(id, cx);
        }
        !ended
    }

    /// An output is saved no more: all of it is, or it cannot be written.
    fn forget_saving(&mut self, id: u64, cx: &mut Context<Self>) {
        for saving in self.savings.extract_if(.., |it| it.output.id == id) {
            saving.output.leave(cx);
        }
        cx.notify();
    }

    /// Save no more of what is being saved here than there is now.
    pub fn stop_saving_output(
        &mut self,
        _: &StopSavingOutput,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_saving(cx);
        cx.notify();
    }

    /// The same, also as the pane is closed.
    pub(super) fn stop_saving(&mut self, cx: &App) {
        for saving in self.savings.drain(..) {
            saving.stop(cx);
        }
    }
}
