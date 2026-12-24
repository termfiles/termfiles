//! What a file pane's UI and core share (see AGENTS.md, "How the crates are
//! split"): the commands the UI sends, the state it draws, and the updates
//! it is handed.

mod entry;
mod home;
mod ops;
mod state;
mod view_options;

use std::path::PathBuf;

pub use entry::{Entry, Kind};
pub use home::{expand_user_path, home_or_root, home_relative};
pub use ops::{Transfer, Trashed, destinations, is_makeable, is_name};
pub use state::{Level, Levels, Listing, Row, State};
pub use view_options::{Arrangement, Columns, Sort, SortKey, ViewOptions};

/// What a file pane's UI asks of its core. Each is the user's doing (a key,
/// a click, the search) unless it says otherwise.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Move the cursor so far, picking the row it lands on alone; wraps at
    /// both ends.
    MoveCursor(Step),
    /// Move the cursor so far, selecting every row from the anchor to
    /// where it lands; stops at the ends.
    ExtendCursor(Step),
    /// Move the cursor so far, picking the row it lands on alone; stops at
    /// the ends (a page).
    JumpCursor(Step),
    /// Put the cursor on the first row shown, or with `true` the last.
    CursorToEnd(bool),
    /// Add the cursor's row to the selection, or take it out, and step down.
    ToggleAndStep,
    /// Select every row shown.
    SelectAll,
    /// Take the cursor off every entry where it may be on none, else select
    /// its row alone: what Escape does.
    ClearCursor,
    /// The left button pressed in the list, after any row took it.
    PressBesideRows,
    /// Select the cursor's row alone again.
    SelectCursorOnly,
    /// The right button pressed on this entry's row, for its menu.
    PointAt(usize),
    /// The left button pressed on this entry's row.
    Press(usize, Held),
    /// The left button released on this entry's row, not having dragged.
    Release(usize, Held),
    /// Narrow the rows to the names matching this, best first.
    SetFilter(String),
    /// Show the rows as these say.
    SetViewOptions(ViewOptions),
    /// Show the directory `dir`, and read it, with the path `shown` in the
    /// header: its own, or for one in a mount the path through what the mount is
    /// of.
    GoTo { dir: PathBuf, shown: PathBuf },
    /// Put the cursor on the row of this name, picking it alone: now, or
    /// when a listing next has it. Not the user's doing.
    PutCursorOn(String),
    /// Put the cursor on the row of this name, picking it alone: one clicked in
    /// another column, whose directory the pane has just moved to.
    PickNamed(String),
    /// Read what is shown again. Not the user's doing.
    Reload,
    /// These paths changed on disk, or, with none, something did: read again
    /// what is shown of where they are. Not the user's doing.
    Changed(Vec<PathBuf>),
    /// Say when what is shown changes on disk, from now on. Not the user's
    /// doing.
    Watch,
}

/// How far a key moves the cursor: `lines` lines down (up, when negative),
/// where a line has `across` entries side by side. A list has one; in a grid
/// the UI says how many fit, which only it knows, and the cursor keeps to
/// its column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub lines: isize,
    pub across: usize,
}

impl Step {
    /// `by` entries on in the order shown: what a list's rows move by, and
    /// the way along a grid's line and on to the next.
    pub fn entries(by: isize) -> Self {
        Self {
            lines: by,
            across: 1,
        }
    }
}

/// The keys held with a press or a release of a row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub shift: bool,
    pub control: bool,
}

/// What a command, or a read finishing, changed.
#[derive(Clone, Debug, Default)]
pub struct Update {
    /// What is shown now.
    pub state: State,
    /// The entry the user moved the cursor to, if they did: for what the
    /// pane feeds its cursor to.
    pub moved_by_hand: Option<PathBuf>,
    /// Whether the cursor's row is to be scrolled into view.
    pub scroll_to_cursor: bool,
}
