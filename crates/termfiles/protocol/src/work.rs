//! What the app's UI asks of its core: a [`Command`], each answered through
//! the [`Answer`] it carries, before the call that hands it over returns.
//!
//! Some are quick (where an archive is mounted) and are asked on the UI
//! thread. Others block (mounting an archive, copying), and the UI hands
//! them over from gpui's background executor, so the UI thread never waits
//! on the disk. Which is which, each says.

use std::path::PathBuf;

use termfiles_file_log_protocol::{Kind, Logged, Record, State};
use termfiles_files_protocol::Entry;

use crate::apps::{Choices, DesktopApp};
use crate::archives::{Mount, MountError};
use crate::change::{Change, Changed};
use crate::drives::{EjectError, Ejected};
use crate::extract::{Failed, Unpacked};
use crate::places::{Edit, Listed, Space};
use crate::shells::Start;
use crate::undo::Undo;

/// Where the core puts its answer to one command.
#[derive(Debug)]
pub struct Answer<T>(flume::Sender<T>);

impl<T> Answer<T> {
    /// An answer to be given, and where it comes out: waited for, or
    /// awaited.
    pub fn new() -> (Self, flume::Receiver<T>) {
        let (give, take) = flume::bounded(1);
        (Self(give), take)
    }

    /// Give `answer`. One asked and no longer waited on is dropped.
    pub fn give(self, answer: T) {
        let _ = self.0.send(answer);
    }
}

/// What an opener is given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A file or a directory, by its path.
    File(PathBuf),
    /// An address of another kind (`https://...`), as it is.
    Address(String),
}

/// Lines of an output being saved as it is printed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputLines {
    /// Those that stay as they are.
    pub settled: String,
    /// Those after them, which the next to be written take the place of.
    pub rest: String,
}

/// What a UI asks of the app's core. Quick unless it says it blocks.
#[derive(Debug)]
pub enum Command {
    // ---- archives as folders ----
    /// Whether archives can be mounted at all: there is a runtime
    /// directory to mount them in.
    ArchivesSetUp(Answer<bool>),
    /// The mount of this archive, if it is mounted.
    MountOf(PathBuf, Answer<Option<Mount>>),
    /// The mount this path is in, the innermost if archives nest.
    MountHolding(PathBuf, Answer<Option<Mount>>),
    /// The mount whose top this directory is.
    MountAt(PathBuf, Answer<Option<Mount>>),
    /// Where a shell meant to go by moving from `from` to `to`: out of the
    /// top of a mount at `from` lands in the directory of mounts, and is
    /// meant as the folder the archive is in.
    MeantBy {
        from: PathBuf,
        to: PathBuf,
        answer: Answer<Option<PathBuf>>,
    },
    /// This path as the UI shows it: through the archive a mount is of.
    Shown(PathBuf, Answer<PathBuf>),
    /// The mounts nothing is in: no directory of `dirs`, and no archive of
    /// `mounting`.
    UnusedMounts {
        dirs: Vec<PathBuf>,
        mounting: Vec<PathBuf>,
        answer: Answer<Vec<Mount>>,
    },
    /// Forget this mount, about to be unmounted.
    ForgetMount(PathBuf),
    /// Mount this archive, and with `remember`, note what it holds, to
    /// tell on leaving whether it changed. Blocks.
    Mount {
        archive: PathBuf,
        remember: bool,
        answer: Answer<Result<Mount, MountError>>,
    },
    /// Unmount this mount, forgotten already, writing back what changed in
    /// it or, with `discard`, putting the archive from before back. The
    /// answer: whether that changed the archive file, and what went wrong on
    /// the way; or why it is still mounted, when it is kept again. Blocks.
    Unmount {
        mount: Mount,
        discard: bool,
        answer: Answer<Result<(bool, Option<String>), String>>,
    },
    /// What is in the mount at this directory now, to compare with what
    /// was. Blocks.
    Fingerprint(PathBuf, Answer<u64>),
    /// Whether this is a file taken for an archive, by its name or its first
    /// bytes. Reads the file.
    IsArchive(PathBuf, Answer<bool>),
    /// Whether this could be entered as an archive, whatever its extension
    /// says: an `.epub` or a `.jar` with one inside. Reads the file.
    HoldsArchive(PathBuf, Answer<bool>),
    /// Where this path goes into an archive: the archive, and the rest of
    /// the path inside it.
    ThroughArchive(PathBuf, Answer<Option<(PathBuf, PathBuf)>>),
    /// The folders in this directory, by name, the hidden among them with
    /// `hidden`. The directory is as the UI shows it, through the archive
    /// for a mount. Reads it; blocks.
    Folders {
        dir: PathBuf,
        hidden: bool,
        answer: Answer<Result<Vec<Entry>, String>>,
    },
    /// The nearest directory there is on the way to this path.
    NearestDir(PathBuf, Answer<Option<PathBuf>>),

    // ---- changing files ----
    /// Do `change`, once what is at each of `replacing` is in the trash.
    /// Blocks.
    Change {
        change: Change,
        replacing: Vec<PathBuf>,
        answer: Answer<Changed>,
    },

    /// Go on with the file at this path, of which the first `settled` bytes
    /// stay, for `WriteOutput`: its number, by which it is held open.
    OpenOutput {
        path: PathBuf,
        settled: u64,
        answer: Answer<Result<u64, String>>,
    },
    /// Write `lines` to this file, after what stays of it. Blocks.
    WriteOutput {
        file: u64,
        lines: OutputLines,
        answer: Answer<Result<(), String>>,
    },
    /// Close this file.
    CloseOutput(u64),

    // ---- what a pick of many has added ----
    /// Add those of these paths not added yet.
    AddChosen(Vec<PathBuf>),
    /// What was added, then those of these paths not in it.
    ChosenWith(Vec<PathBuf>, Answer<Vec<PathBuf>>),
    /// Take this path back from what was added.
    RemoveChosen(PathBuf),
    /// Take back everything added.
    ClearChosen,

    // ---- the folders a places pane lists ----
    /// Edit the list and save it: the list as it is then, or why it is as it
    /// was. Writes a small file.
    EditPlaces(Edit, Answer<Result<Listed, String>>),
    /// How full the file system mounted at this folder is; `None` for a
    /// folder that is not where one is mounted, or is where the disk of `/`
    /// is mounted again. Can block for as long as the drive does not answer.
    Space(PathBuf, Answer<Option<Space>>),
    /// Mount the drive udisks calls this; where it is then, or why it is not.
    /// Can wait for the user to give a password.
    MountDrive(String, Answer<Result<PathBuf, String>>),
    /// Unmount the drive udisks calls this, and turn it off or put it out. Can
    /// take minutes, until all that was written to it is on it.
    EjectDrive(String, Answer<Result<Ejected, EjectError>>),

    // ---- the file log, and taking an operation back ----
    /// Note an operation in the file log, an entry of `kind`: done, or
    /// failed with `failed`, and taken back by `undo`.
    Record {
        logged: Logged,
        failed: Option<String>,
        undo: Option<Undo>,
        kind: Kind,
    },
    /// Mark the log's entry of this number undone.
    MarkUndone(u64),
    /// The log's entries, newest first.
    LogEntries(Answer<Vec<Record<Undo>>>),
    /// The log as a pane draws it.
    LogState(Answer<State>),
    /// Whether every step can be taken, each after the ones before it, or
    /// why not. Reads the disk.
    CheckUndo(Undo, Answer<Result<(), String>>),

    // ---- making and extracting archives ----
    /// What goes in an archive of these paths: the directory the names are
    /// in, and the names; with `smart`, a lone folder's contents. Reads the
    /// folder.
    CompressContents {
        paths: Vec<PathBuf>,
        smart: bool,
        answer: Answer<Option<(PathBuf, Vec<PathBuf>)>>,
    },
    /// Extract this archive into a hidden folder beside it, with the
    /// password if one is given. Blocks.
    Unpack {
        archive: PathBuf,
        password: Option<String>,
        answer: Answer<Result<Unpacked, Failed>>,
    },
    /// Take away what was unpacked and is not to be put in place. Blocks.
    ThrowAway(Unpacked),

    // ---- applications ----
    /// The applications to offer for this file. Blocks.
    AppsFor(PathBuf, Answer<Choices>),
    /// The desktop's default application for this file. Blocks.
    DefaultApp(PathBuf, Answer<Option<DesktopApp>>),
    /// Start `argv`, an application with the file `name` among its
    /// arguments: whether it started.
    Launch {
        argv: Vec<String>,
        name: String,
        answer: Answer<Result<(), String>>,
    },
    /// What to open for this address, which a program in a terminal printed:
    /// or why it is not opened (see [`Target`]).
    HyperlinkTarget(String, Answer<Result<Target, String>>),
    /// The file a link names, as a file pane lists it, to be dragged as one
    /// is. Blocks.
    EntryOf(PathBuf, Answer<Entry>),
    /// Open `target` with the opener `command` (a program and any arguments
    /// before it): whether it started, and in `done`, once it has ended,
    /// whether it opened it.
    Open {
        command: String,
        target: Target,
        done: Answer<Result<(), String>>,
        answer: Answer<Result<(), String>>,
    },

    // ---- shells ----
    /// How to start this program: a shell termfiles has a script for, so
    /// that it runs it. Writes the script's files on a shell's first use.
    ShellStart(String, Answer<Start>),
    /// These paths as typed on this program's command line, each quoted as
    /// its shell needs.
    TypedPaths {
        program: String,
        paths: Vec<PathBuf>,
        answer: Answer<String>,
    },
    /// The file that tells this terminal's shell a move waits (see the
    /// UI's `link::ShellCd`), where there is a runtime directory for it.
    CdMarker(u64, Answer<Option<PathBuf>>),
    /// Make that file: whether it is there.
    Mark(PathBuf, Answer<bool>),
    /// Take that file away.
    Unmark(PathBuf),

    // ---- choosing files, and layouts ----
    /// The name offered to save as, for a pick starting at this path.
    NameToSave(Option<PathBuf>, Answer<String>),
    /// Write what was chosen, a path a line, to `output` or standard
    /// output.
    WriteChoice {
        output: Option<PathBuf>,
        paths: Vec<PathBuf>,
        answer: Answer<Result<(), String>>,
    },
    /// The text of the file at this path, if it reads.
    ReadText(PathBuf, Answer<Option<String>>),
    /// Write a layout file in one step.
    WriteLayout {
        path: PathBuf,
        text: String,
        answer: Answer<Result<(), String>>,
    },
    /// The names of the layouts in this directory.
    ListLayouts(PathBuf, Answer<Result<Vec<String>, String>>),
    /// The file the layout `name` is saved to in `dir`, if it is a name.
    LayoutPath {
        dir: PathBuf,
        name: String,
        answer: Answer<Result<PathBuf, String>>,
    },
}
