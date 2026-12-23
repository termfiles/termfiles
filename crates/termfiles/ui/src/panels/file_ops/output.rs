//! Saving what a command printed in a terminal as a file: asking where, then
//! writing it as any other change to files, so that a taken name is asked
//! about and the file log can undo it. That of a command still running goes on
//! being written as it prints more (see `panels::terminal::saving`).

use gpui::WeakEntity;
use termfiles_files_protocol::expand_user_path;
use termfiles_files_ui::home_dir;
use termfiles_terminal_protocol::Printed;

use super::*;
use crate::panels::terminal::{FollowedOutput, TerminalPanel};

/// The name offered for the file.
const NAME: &str = "output.txt";

/// Where `typed` is, if it is a file's path: from `dir`, unless it starts at
/// `/` or `~`.
fn file_at(typed: &str, dir: &Path) -> Option<PathBuf> {
    let path = dir.join(expand_user_path(typed, home_dir().as_deref()));
    let is_file = !typed.ends_with('/') && path.file_name().is_some();
    is_file.then_some(path)
}

impl Workspace {
    /// Ask where to save `output`, printed in the terminal `panel` whose shell
    /// is in `dir`, and save it there.
    pub fn ask_save_output(
        &mut self,
        output: FollowedOutput,
        panel: WeakEntity<TerminalPanel>,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (from, ended) = (dir.clone(), output.ended);
        let rows = move |typed: &str| {
            let until = if ended {
                ""
            } else {
                ", until the command ends"
            };
            let to = file_at(typed, &from);
            to.map(|to| {
                let row = format!("Save to {}{until}", home_relative(&to));
                (row, typed.to_string())
            })
            .into_iter()
            .collect()
        };
        self.ask_text_among(
            "File to save the output to",
            NAME,
            Box::new(rows),
            window,
            cx,
            move |this, typed, window, cx| match typed.and_then(|typed| file_at(&typed, &dir)) {
                Some(to) => this.save_output(output, panel, to, window, cx),
                None => output.leave(cx),
            },
        );
    }

    /// Save `output` as the file `to`, or under the name `[name-taken]` gives
    /// for a taken one.
    fn save_output(
        &mut self,
        output: FollowedOutput,
        panel: WeakEntity<TerminalPanel>,
        to: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Not asked about as a file's name is: with Replace, the whole folder
        // would go to the trash.
        if to.is_dir() {
            output.leave(cx);
            let why = format!("{} is a folder; nothing was saved", home_relative(&to));
            let _ = self.show_notice(Err(why), cx);
            return;
        }
        let changed = parents(std::slice::from_ref(&to));
        let then = move |workspace: &mut Self,
                         outcome: Outcome,
                         _: &mut Window,
                         cx: &mut Context<Self>| {
            let Some(settled) = only(outcome) else {
                return output.leave(cx);
            };
            let to = shown(&settled.to, cx);
            let mut what = format!("Saved a command's output to {to}");
            if settled.replace {
                what.push_str(", the one there to the trash");
            }
            let path = settled.to.clone();
            let printed = output.take(cx);
            let change = Change::Write {
                path: path.clone(),
                text: format!("{}{}", printed.settled, printed.rest),
            };
            let op = FileOp::new(Logged::new(what), change, changed)
                .replacing([&settled])
                .then(move |workspace, is_written, cx| {
                    if !is_written {
                        return output.leave(cx);
                    }
                    let said =
                        save_on(output, printed, &panel, path, cx).map(|ended| match ended {
                            true => format!("Saved the output to {to}"),
                            false => format!("Saving the output to {to} until the command ends"),
                        });
                    let _ = workspace.show_notice(said, cx);
                });
            workspace.run_file_op(op, cx);
        };
        self.settle_names(
            vec![Wanted::new(to, false)],
            "saved",
            window,
            cx,
            Box::new(then),
        );
    }
}

/// Have `panel` go on saving `output` to the file at `path`, which has what was
/// `printed`, unless that is all of it. Whether it is.
fn save_on(
    output: FollowedOutput,
    printed: Printed,
    panel: &WeakEntity<TerminalPanel>,
    path: PathBuf,
    cx: &mut App,
) -> Result<bool, String> {
    let Some(panel) = panel.upgrade().filter(|_| !printed.ended) else {
        output.leave(cx);
        return Ok(true);
    };
    let settled = printed.settled.len() as u64;
    let saving = panel.update(cx, |panel, cx| {
        panel.save_as_printed(output, path, settled, printed.rest, cx)
    });
    saving.map(|()| false)
}
