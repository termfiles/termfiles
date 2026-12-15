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

use gpui::{App, Context, Window};

use crate::settings::WhenTaken;

use super::file_log::{FileLog, Logged};
use super::panel::home_relative;
use super::workspace::Workspace;

use dialog::Clash;
pub use dialog::{Answer, NameTakenDialog};

/// Where an operation would put a thing.
#[derive(Clone)]
pub struct Wanted {
    pub to: PathBuf,
    /// A folder is numbered on its whole name; a file before its extension.
    pub is_dir: bool,
    /// What the work reads, which cannot be put in the trash to make room
    /// for it: a copy beside its original, the files going in an archive.
    pub sources: Vec<PathBuf>,
    /// Another path the same name takes, which must be free too: a split
    /// archive's first part.
    pub also: Option<fn(&Path) -> PathBuf>,
}

impl Wanted {
    pub fn new(to: PathBuf, is_dir: bool) -> Self {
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
pub struct Settled {
    pub to: PathBuf,
    /// What is at `to` goes to the trash first (see [`make_room`]).
    pub replace: bool,
}

/// Where each [`Wanted`] goes, in their order, `None` for one left out;
/// `None` for all, when the whole was cancelled or refused.
pub type Outcome = Option<Vec<Option<Settled>>>;

/// What is done once settled.
pub type Then = Box<dyn FnOnce(&mut Workspace, Outcome, &mut Window, &mut Context<Workspace>)>;

/// The names of an operation being settled: what it wants, what is settled
/// so far, and what is taken and still to answer.
#[derive(Clone)]
pub struct Clashes {
    wanted: Vec<Wanted>,
    settled: Vec<Option<Settled>>,
    /// The places in `wanted` whose names are taken, still to answer; the
    /// first is the one asked.
    taken: VecDeque<usize>,
    /// Those left out, to report them.
    left_out: Vec<usize>,
}

impl Clashes {
    /// Settle what of `wanted` is free, the free ones first, so that a new
    /// name keeps clear of them too.
    fn new(wanted: Vec<Wanted>) -> Self {
        let mut settled: Vec<Option<Settled>> = Vec::with_capacity(wanted.len());
        let mut taken = VecDeque::new();
        for (ix, each) in wanted.iter().enumerate() {
            if name_taken(each, &each.to, &settled) {
                settled.push(None);
                taken.push_back(ix);
            } else {
                settled.push(Some(Settled {
                    to: each.to.clone(),
                    replace: false,
                }));
            }
        }
        Self {
            wanted,
            settled,
            taken,
            left_out: Vec::new(),
        }
    }

    /// What the dialog shows of the first still to answer.
    fn first(&self, cx: &App) -> Option<Clash> {
        let each = &self.wanted[*self.taken.front()?];
        Some(Clash {
            name: file_name(&each.to),
            folder: home_relative(each.to.parent().unwrap_or(Path::new("/"))),
            offered: file_name(&self.new_name(each, cx)),
            can_replace: self.can_replace(each, cx),
            more: self.taken.len() - 1,
        })
    }

    /// Do as `answer` says with the first still to answer, and with the rest
    /// too if `for_rest`; or what is wrong with it, nothing being done.
    fn settle(&mut self, answer: &Answer, for_rest: bool, cx: &App) -> Result<(), String> {
        let Some(&ix) = self.taken.front() else {
            return Ok(());
        };
        let each = &self.wanted[ix];
        match answer {
            Answer::Rename(name) => {
                let to = each.to.with_file_name(name);
                if !termfiles_files_protocol::is_name(name) {
                    return Err(format!("“{name}” is not a name"));
                }
                if name_taken(each, &to, &self.settled) {
                    return Err(format!("{name} is taken too"));
                }
                self.settled[ix] = Some(Settled { to, replace: false });
            }
            Answer::Replace => self.replace(ix),
            Answer::Skip => self.left_out.push(ix),
        }
        self.taken.pop_front();
        if !for_rest {
            return Ok(());
        }
        for ix in std::mem::take(&mut self.taken) {
            match answer {
                Answer::Rename(_) => self.rename(ix, cx),
                Answer::Replace if self.can_replace(&self.wanted[ix], cx) => self.replace(ix),
                // One that cannot be replaced is still asked about.
                Answer::Replace => self.taken.push_back(ix),
                Answer::Skip => self.left_out.push(ix),
            }
        }
        Ok(())
    }

    /// Give `wanted[ix]` a new name by itself.
    fn rename(&mut self, ix: usize, cx: &App) {
        let to = self.new_name(&self.wanted[ix], cx);
        self.settled[ix] = Some(Settled { to, replace: false });
    }

    /// Have `wanted[ix]` take the place of what is there.
    fn replace(&mut self, ix: usize) {
        let to = self.wanted[ix].to.clone();
        self.settled[ix] = Some(Settled { to, replace: true });
    }

    /// The free name `[name-taken]` gives `each`.
    fn new_name(&self, each: &Wanted, cx: &App) -> PathBuf {
        let pattern = &crate::settings::get(cx).name_taken.new_name;
        pattern.free(&each.to, each.is_dir, |path| {
            name_taken(each, path, &self.settled)
        })
    }

    /// Whether what is at `each`'s place can go to the trash to make room:
    /// something there of its own (not another thing of this operation, nor
    /// what the work reads), the one name it takes, and a trash to go to (an
    /// archive has none).
    fn can_replace(&self, each: &Wanted, cx: &App) -> bool {
        let to = &each.to;
        let mut settled = self.settled.iter().flatten();
        let ours = settled.any(|settled| settled.to == *to);
        let read = each
            .sources
            .iter()
            .any(|source| source == to || to.starts_with(source));
        let in_archive = crate::work::Core::get(cx)
            .ask(|answer| termfiles_protocol::work::Command::MountHolding(to.to_path_buf(), answer))
            .is_some();
        to.symlink_metadata().is_ok() && !ours && !read && each.also.is_none() && !in_archive
    }
}

/// The place settled for an operation of one thing; `None` when it was
/// left out, cancelled or refused.
pub fn only(outcome: Outcome) -> Option<Settled> {
    outcome?.into_iter().next().flatten()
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

/// Move what is at each replacing [`Settled`]'s place to the trash, saying
/// where each went, for an undo to put it back. Blocks; for the work to do
/// first.
pub fn make_room<'a>(
    core: &crate::work::Core,
    settled: impl IntoIterator<Item = &'a Settled>,
) -> Result<Vec<termfiles_files_protocol::Trashed>, String> {
    let room: Vec<PathBuf> = settled
        .into_iter()
        .filter(|settled| settled.replace)
        .map(|settled| settled.to.clone())
        .collect();
    if room.is_empty() {
        return Ok(Vec::new());
    }
    core.ask(|answer| termfiles_protocol::work::Command::Trash(room, answer))
}

impl Workspace {
    /// Work out where each of `wanted` goes, as `[name-taken]` says, and
    /// then do `then` with it: at once, or once the dialog is answered.
    /// `verb` is what the operation does, for "nothing was copied".
    pub fn settle_names(
        &mut self,
        wanted: Vec<Wanted>,
        verb: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let mut clashes = Clashes::new(wanted);
        let Some(&first) = clashes.taken.front() else {
            return then(self, Some(clashes.settled), window, cx);
        };
        match crate::settings::get(cx).name_taken.then {
            WhenTaken::Refuse => {
                let first = &clashes.wanted[first];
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
                let left_out: Vec<usize> = clashes.taken.into();
                self.say_left_out(&clashes.wanted, &left_out, cx);
                then(self, Some(clashes.settled), window, cx)
            }
            WhenTaken::Rename => {
                for ix in std::mem::take(&mut clashes.taken) {
                    clashes.rename(ix, cx);
                }
                then(self, Some(clashes.settled), window, cx)
            }
            // Looked at again at its turn: what closes first may take, or
            // free, a name of these.
            WhenTaken::Ask if self.modals.is_open() => self.after_modal(move |this, window, cx| {
                this.settle_names(clashes.wanted, verb, window, cx, then);
            }),
            WhenTaken::Ask => self.ask_in_modal(
                move |window, cx| NameTakenDialog::new(clashes, window, cx),
                window,
                cx,
                move |this, answer, window, cx| {
                    let outcome = answer.map(|clashes| {
                        this.say_left_out(&clashes.wanted, &clashes.left_out, cx);
                        clashes.settled
                    });
                    then(this, outcome, window, cx);
                },
            ),
        }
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
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
