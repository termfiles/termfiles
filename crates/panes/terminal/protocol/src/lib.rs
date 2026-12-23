//! What a terminal's UI and core share (see AGENTS.md, "How the crates are
//! split"): the screen the core fills and the UI draws, what the user does,
//! and the commands and updates between them.

mod hyperlink;
mod input;
mod screen;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use hyperlink::{HYPERLINK_SCHEMES, Hyperlink, HyperlinkSpan};
pub use input::{KeyAction, Keystroke, Mods, MouseAction, MouseButton, MouseInput, PointerPos};
pub use screen::{
    Attrs, Cell, Cursor, CursorShape, Frame, FrameOutput, Image, MatchSpan, OutputUses,
    OutputWindow, PixelFormat, Placement, Rgb8, Run, Screen, SelectedSpan,
};

/// The screen as the core last filled it, which the UI reads as it paints.
/// Shared rather than sent with each update: a full grid many times a
/// second is more than is worth copying, and the painter reads it under the
/// lock only for the moment it takes.
pub type SharedScreen = Arc<Mutex<Screen>>;

/// Kernel-level window size. The pixel fields are advisory; libghostty reads them
/// back for image protocols and size-report queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl Default for Size {
    /// 80x24 of 8x16 cells: for a terminal with nothing drawn to size it by,
    /// as a test's. The window's terminals start at the grid the measured
    /// cells make of the window (`grid_for` in the app's UI), and take their
    /// pane's own once it is first drawn.
    fn default() -> Self {
        Self {
            cols: 80,
            rows: 24,
            cell_width: 8,
            cell_height: 16,
        }
    }
}

/// What a terminal's UI asks of its core.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Send a key to the child.
    Key(Keystroke, KeyAction),
    /// Send the release of a key sent before.
    KeyReleased(Keystroke),
    /// Send text the user typed, such as an IME commit, as it is.
    TypeText(String),
    /// Paste text, bracketed when the child asked for that.
    Paste(String),
    /// Report the mouse to a child tracking it.
    Mouse(MouseInput),
    /// A button went down over the grid: start a selection.
    SelectPress(PointerPos),
    /// The pointer moved with the button held.
    SelectDrag(PointerPos),
    /// The button came up.
    SelectRelease(PointerPos),
    /// Select the scrollback and the screen.
    SelectAll,
    /// Scroll the viewport; negative moves back into history.
    Scroll(isize),
    /// Scroll so that a prompt is at the top of the view: the `n`th one
    /// above the top row when negative, below it when positive. Past the
    /// last prompt, back to the bottom.
    ScrollToPrompt(isize),
    /// Answer `Reply::Rows` with how far `ScrollToPrompt` with this count
    /// would scroll, in rows of the view, with the sign `Scroll` takes; for
    /// a UI that moves there itself, smoothly.
    RowsToPrompt(isize),
    /// Fold the output of the command at this row of the view, or unfold
    /// the fold shown there.
    ToggleFold { row: u16 },
    /// Fold the output of the last command; see `LastOutput`.
    FoldLastOutput,
    /// Unfold every fold.
    UnfoldAll,
    /// Scroll the output at this row of the view, of which only some is
    /// shown, by `lines`; negative goes back.
    ScrollOutput { row: u16, lines: isize },
    /// Show all of the output at this row of the view, however tall, or
    /// only as much as is allowed again.
    ToggleOutputHeight { row: u16 },
    /// Show at most `rows` rows of this output ([`FrameOutput::first`]), in
    /// place of as many as are allowed; with all it has, however tall it
    /// is, unless it is still being printed.
    SetOutputHeight { output: usize, rows: usize },
    /// Keep the top of the view where it is as outputs change their height,
    /// with nothing under the last row if they get shorter; or let go of it,
    /// back to following the output if it was.
    HoldView(bool),
    /// Show each command as a block, or all of them as one text.
    SetBlocks(Option<Blocks>),
    /// Size the grid and the child's window.
    Resize(Size),
    /// The default text, background and cursor colors.
    SetDefaultColors {
        foreground: Rgb8,
        background: Rgb8,
        cursor: Rgb8,
    },
    /// The cursor while the child asks for none of its own.
    SetDefaultCursor { shape: CursorShape, blinking: bool },
    /// From now on, take in what the child writes as it comes.
    StartReading,
    /// Take in what the child has written so far, now: for a test, which
    /// does not start reading.
    ReadNow,
    /// Take in `bytes` as though the child had written them: for a test,
    /// which shows output without a child to write it.
    Feed(Vec<u8>),
    /// Answer `Reply::Text` with the selected text.
    SelectedText,
    /// Answer `Reply::Text` with the output of the last command.
    LastOutput,
    /// Answer `Reply::Text` with the output of the command at this row of
    /// the view: the output the row is in, or the one folded there.
    OutputAt { row: u16 },
    /// Answer `Reply::Text` with the command run in this block
    /// ([`Frame::block`]), as it was typed.
    CommandOf { block: usize },
    /// Follow the output at this row of the view, or with `None` the last
    /// command's, to be asked for with `TakePrinted` as it is printed. Answers
    /// `Reply::Followed`.
    Follow { row: Option<u16> },
    /// Stop following this output.
    Unfollow { id: u64 },
    /// Answer `Reply::Yes` with whether the output at this row of the view is
    /// followed, and still printed.
    IsFollowed { row: u16 },
    /// Answer `Reply::Printed` with what this output, followed, has printed
    /// since this was last asked. Once it has ended it is followed no more.
    TakePrinted { id: u64 },
    /// Search the scrollback and the screen for this, and go to the match
    /// nearest to the end of the view going back from there, or from where the
    /// view was as the search was opened. `State::matches` says what there is.
    Search(Query),
    /// Search only the output at this row of the view, or with `None` the last
    /// command's, for what is searched for, and go to its last match. Opens a
    /// search if none is open. Answers `Reply::Yes` with whether there is one.
    SearchOutput { row: Option<u16> },
    /// Search everything again.
    WidenSearch,
    /// Go to the match before the one gone to last, or the one after it.
    GoToMatch { back: bool },
    /// Search no more.
    EndSearch,
    /// Answer `Reply::Foldable` with what `ToggleFold` would do at this row
    /// of the view.
    FoldableAt { row: u16 },
    /// Answer `Reply::OutputHeight` with how much of the output at this
    /// row of the view is shown.
    OutputHeightAt { row: u16 },
    /// Answer `Reply::Hyperlink` with the link in this cell of the viewport.
    HyperlinkAt { col: u16, row: u16 },
    /// Answer `Reply::Path` with the working directory of the program
    /// started (the shell).
    Cwd,
    /// Answer `Reply::Path` with the program in the terminal's foreground.
    ForegroundProgram,
    /// Answer `Reply::Yes` with whether the program started is reading the
    /// keys itself (a shell at its prompt).
    AtPrompt,
}

/// What a command asking something is answered with.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Text(Option<String>),
    Followed(Option<Followed>),
    Printed(Option<Printed>),
    Hyperlink(Option<Hyperlink>),
    Path(Option<PathBuf>),
    Yes(bool),
    Foldable(Option<Foldable>),
    Rows(isize),
    OutputHeight(Option<OutputHeight>),
}

/// An output being followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Followed {
    pub id: u64,
    /// Whether its command had ended already.
    pub ended: bool,
}

/// What a followed output has printed since it was last asked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Printed {
    /// The lines that are as they will stay, to go after those before.
    pub settled: String,
    /// The lines after them as they are now, which the program can still
    /// draw over: to be told again, as they are then.
    pub rest: String,
    /// Whether that is all of it, its command having ended.
    pub ended: bool,
}

/// What to search for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    /// Whether upper and lower case differ.
    pub match_case: bool,
    /// Whether `text` is a regular expression, looked for in each line.
    pub is_regex: bool,
}

/// What a search has found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matches {
    pub count: usize,
    /// Whether there are more before them: only the last of very many are told.
    pub has_more: bool,
    /// Which of them is gone to, counted from 1 at the top.
    pub current: Option<usize>,
    /// Whether only one output is searched.
    pub in_output: bool,
    /// Why nothing can be searched for: what is wrong with the regular
    /// expression.
    pub problem: Option<String>,
}

/// How commands are shown as blocks: each in a frame of its own, where the
/// shell marks its prompts (OSC 133).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Blocks {
    /// The rows of an output shown at most, the rest to be scrolled to;
    /// 0 for all of them.
    pub output_rows: u16,
    /// Leave out the empty rows a prompt starts with, and those between a
    /// command and its output.
    pub trims_prompts: bool,
}

/// How much is shown of an output taller than is allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputHeight {
    /// As many rows as are allowed.
    Limited,
    /// All of it, as the user asked.
    Full,
}

/// What `Command::ToggleFold` does at a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Foldable {
    /// Fold the output the row is in.
    Fold,
    /// Unfold the fold the row shows.
    Unfold,
}

/// What a terminal shows besides its screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The title the child set, if any.
    pub title: Option<String>,
    /// Whether the child still runs: its output has not ended.
    pub running: bool,
    /// Whether the child wants the mouse.
    pub mouse_tracking: bool,
    /// Whether anything is selected.
    pub has_selection: bool,
    /// What a search has found, while one is open.
    pub matches: Option<Matches>,
    /// The grid's size, as last set.
    pub size: Size,
}

/// What a command, or output taken in, changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub state: State,
    /// Whether the child's output was taken in: the screen may have
    /// changed, and so may where the shell is.
    pub output: bool,
    /// The answer to a command asking something.
    pub reply: Option<Reply>,
}
