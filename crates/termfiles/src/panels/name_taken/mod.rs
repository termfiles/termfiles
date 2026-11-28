//! What a change to files does when a name it would give is taken, as
//! `[name-taken]` says (see [`crate::settings::NameTakenSettings`]): ask,
//! give a new name from `new-name`, leave that one out, or refuse it all.
//!
//! An operation says where each of its things would land
//! ([`Wanted`]), and [`Workspace::settle_names`] works out where each does
//! go ([`Settled`]), or that it is left out, and hands that back. Asking is
//! the [`dialog`]'s, one taken name at a time, over the window: the new
//! name it offers can be changed, the one there can be put in the trash to
//! make room, or this one left out; and what is chosen can be done for
//! the rest at once. Nothing is written over unasked, and what is put in
//! the trash for room goes there only when the work starts
//! ([`make_room`]).

mod dialog;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Entity, Window};

use crate::settings::{Settings, WhenTaken};

use super::file_log::{FileLog, Logged};
use super::panel::home_relative;
use super::workspace::Workspace;

pub(super) use dialog::{Answer, NameTakenDialog};
use dialog::{Clash, DialogEvent};

/// Where an operation would put a thing.
pub(super) struct Wanted {
    pub(super) to: PathBuf,
    /// A folder is numbered on its whole name; a file before its extension.
    pub(super) is_dir: bool,
    /// What the work reads, which cannot be put in the trash to make room
    /// for it: a copy beside its original, the files going in an archive.
    pub(super) sources: Vec<PathBuf>,
    /// Another path the same name takes, which must be free too: a split
    /// archive's first part.
    pub(super) also: Option<fn(&Path) -> PathBuf>,
}

impl Wanted {
    pub(super) fn new(to: PathBuf, is_dir: bool) -> Self {
        Self {
            to,
            is_dir,
            sources: Vec::new(),
            also: None,
        }
    }
}

/// Where a thing goes, once settled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Settled {
    pub(super) to: PathBuf,
    /// What is at `to` goes to the trash first (see [`make_room`]).
    pub(super) replace: bool,
}

/// Where each [`Wanted`] goes, in their order, `None` for one left out;
/// `None` for all, when the whole was cancelled or refused.
pub(super) type Outcome = Option<Vec<Option<Settled>>>;

/// What is done once settled.
pub(super) type Then =
    Box<dyn FnOnce(&mut Workspace, Outcome, &mut Window, &mut Context<Workspace>)>;

/// A settling under way, while the dialog asks.
pub(super) struct Settling {
    wanted: Vec<Wanted>,
    settled: Vec<Option<Settled>>,
    /// The places in `wanted` whose names are taken, still to answer; the
    /// first is the one asked.
    clashes: VecDeque<usize>,
    /// Those left out, to say so.
    left_out: Vec<usize>,
    then: Then,
    pub(super) dialog: Entity<NameTakenDialog>,
}

/// Whether `path` is taken: on disk, or by another thing of the same
/// operation.
fn is_taken(path: &Path, settled: &[Option<Settled>]) -> bool {
    path.symlink_metadata().is_ok() || settled.iter().flatten().any(|settled| settled.to == path)
}

/// Whether `wanted`'s name `to` is taken, with what else it takes.
fn name_taken(wanted: &Wanted, to: &Path, settled: &[Option<Settled>]) -> bool {
    is_taken(to, settled) || wanted.also.is_some_and(|also| is_taken(&also(to), settled))
}

/// Move what is at each replacing [`Settled`]'s place to the trash. Blocks;
/// for the work to do first.
pub(super) fn make_room<'a>(settled: impl IntoIterator<Item = &'a Settled>) -> Result<(), String> {
    let room: Vec<PathBuf> = settled
        .into_iter()
        .filter(|settled| settled.replace)
        .map(|settled| settled.to.clone())
        .collect();
    if room.is_empty() {
        return Ok(());
    }
    termfiles_files::trash(&room)
}

impl Workspace {
    /// Work out where each of `wanted` goes, as `[name-taken]` says, and
    /// then do `then` with it: at once, or once the dialog is answered.
    /// `verb` is what the operation does, for "nothing was copied".
    pub(super) fn settle_names(
        &mut self,
        wanted: Vec<Wanted>,
        verb: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        if self.settling.is_some() {
            let _ = self.show_notice(Err("a taken name is being asked about already".into()), cx);
            return then(self, None, window, cx);
        }
        let mut settled: Vec<Option<Settled>> = Vec::with_capacity(wanted.len());
        let mut clashes = VecDeque::new();
        // The free ones first, so a new name keeps clear of them too.
        for (ix, each) in wanted.iter().enumerate() {
            if name_taken(each, &each.to, &settled) {
                settled.push(None);
                clashes.push_back(ix);
            } else {
                settled.push(Some(Settled {
                    to: each.to.clone(),
                    replace: false,
                }));
            }
        }
        if clashes.is_empty() {
            return then(self, Some(settled), window, cx);
        }
        let taken = &Settings::get(cx).name_taken;
        match taken.then {
            WhenTaken::Refuse => {
                let first = &wanted[clashes[0]];
                let why = format!(
                    "{} already has {}; nothing was {verb}",
                    home_relative(first.to.parent().unwrap_or(Path::new("/"))),
                    file_name(&first.to),
                );
                let _ = self.show_notice(Err(why.clone()), cx);
                let what = format!("Nothing {verb}: a name is taken");
                FileLog::record(cx, Logged::new(what), Some(why));
                then(self, None, window, cx)
            }
            WhenTaken::Skip => {
                let left_out: Vec<usize> = clashes.into();
                self.say_left_out(&wanted, &left_out, cx);
                then(self, Some(settled), window, cx)
            }
            WhenTaken::Rename => {
                let pattern = taken.new_name.clone();
                for ix in clashes {
                    let each = &wanted[ix];
                    let to = pattern.free(&each.to, each.is_dir, |path| {
                        name_taken(each, path, &settled)
                    });
                    settled[ix] = Some(Settled { to, replace: false });
                }
                then(self, Some(settled), window, cx)
            }
            WhenTaken::Ask => {
                let first = clash(&wanted, &settled, clashes[0], clashes.len() - 1, cx);
                let dialog = cx.new(|cx| NameTakenDialog::new(first, window, cx));
                cx.subscribe_in(&dialog, window, Self::on_name_taken_dialog)
                    .detach();
                self.settling = Some(Settling {
                    wanted,
                    settled,
                    clashes,
                    left_out: Vec::new(),
                    then,
                    dialog,
                });
                cx.notify();
            }
        }
    }

    fn on_name_taken_dialog(
        &mut self,
        dialog: &Entity<NameTakenDialog>,
        event: &DialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut settling) = self.settling.take() else {
            return;
        };
        let DialogEvent::Answered(answer, for_rest) = event;
        let Some(ix) = settling.clashes.front().copied() else {
            return;
        };
        match answer {
            Answer::Cancel => {
                dialog.update(cx, |dialog, cx| dialog.restore_focus(window, cx));
                cx.notify();
                return (settling.then)(self, None, window, cx);
            }
            Answer::Rename(name) => {
                let each = &settling.wanted[ix];
                let to = each.to.with_file_name(name);
                let problem =
                    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
                        Some(format!("“{name}” is not a name"))
                    } else if name_taken(each, &to, &settling.settled) {
                        Some(format!("{name} is taken too"))
                    } else {
                        None
                    };
                if let Some(problem) = problem {
                    dialog.update(cx, |dialog, cx| dialog.set_problem(problem, cx));
                    self.settling = Some(settling);
                    return;
                }
                settling.settled[ix] = Some(Settled { to, replace: false });
            }
            Answer::Replace => {
                let to = settling.wanted[ix].to.clone();
                settling.settled[ix] = Some(Settled { to, replace: true });
            }
            Answer::Skip => settling.left_out.push(ix),
        }
        settling.clashes.pop_front();
        if *for_rest {
            let pattern = Settings::get(cx).name_taken.new_name.clone();
            let mut asked = VecDeque::new();
            for ix in std::mem::take(&mut settling.clashes) {
                let each = &settling.wanted[ix];
                match answer {
                    Answer::Rename(_) => {
                        let to = pattern.free(&each.to, each.is_dir, |path| {
                            name_taken(each, path, &settling.settled)
                        });
                        settling.settled[ix] = Some(Settled { to, replace: false });
                    }
                    Answer::Replace if can_replace(each, &settling.settled, cx) => {
                        let to = each.to.clone();
                        settling.settled[ix] = Some(Settled { to, replace: true });
                    }
                    // One that cannot be replaced is still asked about.
                    Answer::Replace => asked.push_back(ix),
                    Answer::Skip | Answer::Cancel => settling.left_out.push(ix),
                }
            }
            settling.clashes = asked;
        }
        if let Some(&next) = settling.clashes.front() {
            let more = settling.clashes.len() - 1;
            let next = clash(&settling.wanted, &settling.settled, next, more, cx);
            dialog.update(cx, |dialog, cx| dialog.show(next, window, cx));
            self.settling = Some(settling);
            return;
        }
        dialog.update(cx, |dialog, cx| dialog.restore_focus(window, cx));
        cx.notify();
        self.say_left_out(&settling.wanted, &settling.left_out, cx);
        (settling.then)(self, Some(settling.settled), window, cx);
    }

    /// Say which of `wanted` were left out, their names being taken.
    fn say_left_out(&mut self, wanted: &[Wanted], left_out: &[usize], cx: &mut Context<Self>) {
        let said = match left_out {
            [] => return,
            [one] => {
                let to = &wanted[*one].to;
                format!(
                    "Left out {}: {} has one already",
                    file_name(to),
                    home_relative(to.parent().unwrap_or(Path::new("/")))
                )
            }
            many => format!("Left out {} whose names are taken", many.len()),
        };
        let details = match left_out {
            [_] => Vec::new(),
            many => many
                .iter()
                .map(|ix| super::file_log::shown(&wanted[*ix].to, cx))
                .collect(),
        };
        FileLog::record(cx, Logged::new(said.clone()).with_details(details), None);
        let _ = self.show_notice(Ok(said), cx);
    }

    /// The open name dialog, over everything else, and a backdrop whose
    /// click cancels, as the Compress modal's does.
    pub(super) fn render_name_taken_dialog(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl gpui::IntoElement + use<>> {
        use gpui::prelude::*;
        let dialog = self.settling.as_ref()?.dialog.clone();
        let cancel = dialog.clone();
        Some(
            gpui::div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .pt(gpui::px(96.0))
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |_, _: &gpui::MouseDownEvent, _, cx| {
                        cancel.update(cx, |dialog, cx| dialog.answer(Answer::Cancel, cx));
                    }),
                )
                .child(dialog),
        )
    }
}

/// Whether what is at `wanted`'s place can go to the trash to make room:
/// something there of its own (not another thing of this operation, nor
/// what the work reads), the one name it takes, and a trash to go to (an
/// archive has none).
fn can_replace(wanted: &Wanted, settled: &[Option<Settled>], cx: &gpui::App) -> bool {
    let to = &wanted.to;
    let ours = settled.iter().flatten().any(|settled| settled.to == *to);
    let read = wanted
        .sources
        .iter()
        .any(|source| source == to || to.starts_with(source));
    let in_archive = crate::archives::Archives::get(cx)
        .is_some_and(|archives| archives.mount_holding(to).is_some());
    to.symlink_metadata().is_ok() && !ours && !read && wanted.also.is_none() && !in_archive
}

/// What the dialog shows of `wanted[ix]`, with `more` still to ask after it.
fn clash(
    wanted: &[Wanted],
    settled: &[Option<Settled>],
    ix: usize,
    more: usize,
    cx: &gpui::App,
) -> Clash {
    let each = &wanted[ix];
    let pattern = &Settings::get(cx).name_taken.new_name;
    let offered = pattern.free(&each.to, each.is_dir, |path| {
        name_taken(each, path, settled)
    });
    Clash {
        name: file_name(&each.to),
        folder: home_relative(each.to.parent().unwrap_or(Path::new("/"))),
        offered: file_name(&offered),
        can_replace: can_replace(each, settled, cx),
        more,
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
